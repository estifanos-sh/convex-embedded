use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use turso_core::io::{CompletionGroup, FileSyncType, WriteBatch};
use turso_core::{Buffer, Completion, CompletionError, File, MemoryIO, Result, IO};

struct Pending {
    pos: u64,
    buffer: Arc<Buffer>,
    completion: Completion,
}

#[derive(Clone, Copy)]
struct Refusal {
    index: usize,
    completed: bool,
}

#[derive(Default)]
struct Queue {
    writes: VecDeque<Pending>,
    submissions: usize,
    refusal: Option<Refusal>,
}

#[derive(Default)]
struct RetainingFile {
    queue: Mutex<Queue>,
}

#[test]
fn concurrent_completion_and_group_attachment_notifies_exactly_once() {
    for failed in [false, true] {
        for _ in 0..1024 {
            let child = Completion::new_write(|_| {});
            let worker = child.clone();
            let calls = Arc::new(AtomicUsize::new(0));
            let count = calls.clone();
            let mut group = CompletionGroup::new(move |_| {
                count.fetch_add(1, Ordering::SeqCst);
            });
            group.add(&child);
            let thread = std::thread::spawn(move || {
                if failed {
                    worker.error(CompletionError::ShortWrite);
                } else {
                    worker.complete(1);
                }
            });
            let completion = group.build();
            thread.join().unwrap();
            assert!(completion.finished());
            assert_eq!(completion.succeeded(), !failed);
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }
    }
}

impl File for RetainingFile {
    fn lock_file(&self, _: bool) -> Result<()> {
        Ok(())
    }
    fn unlock_file(&self) -> Result<()> {
        Ok(())
    }
    fn pread(&self, _: u64, _: Completion) -> Result<Completion> {
        unreachable!()
    }
    fn pwrite(&self, pos: u64, buffer: Arc<Buffer>, completion: Completion) -> Result<Completion> {
        completion.keep_write_buffer_alive(buffer.clone());
        let mut queue = self.queue.lock().unwrap();
        let index = queue.submissions;
        queue.submissions += 1;
        if let Some(refusal) = queue.refusal.filter(|refusal| refusal.index == index) {
            if refusal.completed {
                completion.complete(i32::try_from(buffer.len()).unwrap());
            }
            return Err(CompletionError::ShortWrite.into());
        }
        queue.writes.push_back(Pending {
            pos,
            buffer,
            completion: completion.clone(),
        });
        Ok(completion)
    }
    fn sync(&self, _: Completion, _: FileSyncType) -> Result<Completion> {
        unreachable!()
    }
    fn size(&self) -> Result<u64> {
        unreachable!()
    }
    fn truncate(&self, _: u64, _: Completion) -> Result<Completion> {
        unreachable!()
    }
}

#[test]
fn write_batch_keeps_prior_submissions_owned_when_a_later_submission_refuses() {
    for refused in 0..3 {
        let file = Arc::new(RetainingFile::default());
        file.queue.lock().unwrap().refusal = Some(Refusal {
            index: refused,
            completed: false,
        });
        let buffers = [Arc::new(Buffer::new(vec![1]))];
        let mut batch = WriteBatch::new(file.clone());
        for pos in 0..3 {
            batch.writev(pos, &buffers);
        }
        let mut completions = Vec::new();
        let error = batch.submit(&mut completions).unwrap_err();
        assert!(matches!(
            error,
            turso_core::LimboError::CompletionError(CompletionError::ShortWrite)
        ));
        assert_eq!(completions.len(), refused);
        assert!(completions.iter().all(|completion| !completion.finished()));
        while let Some(pending) = file.queue.lock().unwrap().writes.pop_front() {
            pending.completion.complete(1);
        }
        assert!(completions.iter().all(Completion::succeeded));
    }
}

#[test]
fn default_vectored_write_waits_for_every_child_in_either_completion_order() {
    for failed_index in 0..3 {
        for reverse in [false, true] {
            let file = RetainingFile::default();
            let calls = Arc::new(AtomicUsize::new(0));
            let count = calls.clone();
            let parent = Completion::new_write(move |result| {
                assert_eq!(result, Err(CompletionError::ShortWrite));
                count.fetch_add(1, Ordering::SeqCst);
            });
            let buffer = Arc::new(Buffer::new(vec![1]));
            let weak = Arc::downgrade(&buffer);
            let aggregate = file
                .pwritev(0, vec![buffer.clone(), buffer.clone(), buffer], parent)
                .unwrap();
            for remaining in (0..3).rev() {
                assert!(!aggregate.finished());
                assert_eq!(calls.load(Ordering::SeqCst), 0);
                assert!(weak.upgrade().is_some());
                let mut queue = file.queue.lock().unwrap();
                let child = if reverse {
                    queue.writes.pop_back()
                } else {
                    queue.writes.pop_front()
                }
                .unwrap();
                assert_eq!(queue.writes.len(), remaining);
                drop(queue);
                if child.pos == failed_index {
                    child.completion.error(CompletionError::ShortWrite);
                } else {
                    child
                        .completion
                        .complete(i32::try_from(child.buffer.len()).unwrap());
                }
            }
            assert!(aggregate.finished());
            assert!(MemoryIO::new().wait_for_completion(aggregate).is_err());
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            assert!(weak.upgrade().is_none());
        }
    }
}

#[test]
fn default_vectored_write_retains_prior_children_after_submission_refusal() {
    for refused_index in 0..3 {
        for completed in [false, true] {
            let file = RetainingFile::default();
            file.queue.lock().unwrap().refusal = Some(Refusal {
                index: refused_index,
                completed,
            });
            let calls = Arc::new(AtomicUsize::new(0));
            let count = calls.clone();
            let parent = Completion::new_write(move |result| {
                assert_eq!(result, Err(CompletionError::ShortWrite));
                count.fetch_add(1, Ordering::SeqCst);
            });
            let buffers = (0..3).map(|_| Arc::new(Buffer::new(vec![1]))).collect();
            let result = file.pwritev(0, buffers, parent.clone());
            assert_eq!(file.queue.lock().unwrap().submissions, refused_index + 1);
            assert_eq!(file.queue.lock().unwrap().writes.len(), refused_index);
            if refused_index == 0 {
                assert!(result.is_err());
            } else {
                let aggregate = result.unwrap();
                for remaining in (0..refused_index).rev() {
                    assert!(!parent.finished());
                    assert!(!aggregate.finished());
                    assert_eq!(calls.load(Ordering::SeqCst), 0);
                    let child = file.queue.lock().unwrap().writes.pop_back().unwrap();
                    child.completion.complete(1);
                    assert_eq!(file.queue.lock().unwrap().writes.len(), remaining);
                }
                assert!(aggregate.finished());
                assert!(MemoryIO::new().wait_for_completion(aggregate).is_err());
            }
            assert!(parent.finished());
            assert_eq!(parent.get_error(), Some(CompletionError::ShortWrite));
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }
    }
}

#[test]
fn a_group_with_a_prefailed_child_waits_for_every_pending_sibling() {
    for failed_index in 0..3 {
        let callbacks = Arc::new(AtomicUsize::new(0));
        let count = callbacks.clone();
        let mut builder = CompletionGroup::new(move |result| {
            assert_eq!(result, Err(CompletionError::ShortWrite));
            count.fetch_add(1, Ordering::SeqCst);
        });
        let children: Vec<_> = (0..3).map(|_| Completion::new_write(|_| {})).collect();
        children[failed_index].error(CompletionError::ShortWrite);
        for child in &children {
            builder.add(child);
        }
        let group = builder.build();
        assert!(!group.finished());
        assert_eq!(callbacks.load(Ordering::SeqCst), 0);
        let mut pending = children.iter().filter(|child| !child.finished());
        pending.next().unwrap().complete(1);
        assert!(!group.finished());
        assert_eq!(callbacks.load(Ordering::SeqCst), 0);
        pending.next().unwrap().complete(1);
        assert!(group.finished());
        assert!(!group.succeeded());
        assert_eq!(group.get_error(), Some(CompletionError::ShortWrite));
        assert!(MemoryIO::new().wait_for_completion(group).is_err());
        assert_eq!(callbacks.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn nested_groups_preserve_the_first_error_without_finishing_early() {
    let first = Completion::new_write(|_| {});
    let second = Completion::new_write(|_| {});
    let third = Completion::new_write(|_| {});
    first.error(CompletionError::ShortWrite);
    let mut inner = CompletionGroup::new(|_| {});
    inner.add(&first);
    inner.add(&second);
    let inner = inner.build();
    let mut outer = CompletionGroup::new(|_| {});
    outer.add(&inner);
    outer.add(&third);
    let outer = outer.build();
    second.error(CompletionError::Aborted);
    assert!(inner.finished());
    assert!(!outer.finished());
    third.complete(1);
    assert!(outer.finished());
    assert_eq!(outer.get_error(), Some(CompletionError::ShortWrite));
    assert!(MemoryIO::new().wait_for_completion(outer).is_err());
}

#[test]
fn a_fully_completed_failed_group_reports_its_error_to_waiters() {
    let first = Completion::new_write(|_| {});
    let second = Completion::new_write(|_| {});
    first.error(CompletionError::ShortWrite);
    second.complete(1);
    let mut builder = CompletionGroup::new(|_| {});
    builder.add(&first);
    builder.add(&second);
    let group = builder.build();
    assert!(group.finished());
    assert!(!group.succeeded());
    assert!(MemoryIO::new().wait_for_completion(group).is_err());
}
