#![no_main]

use libfuzzer_sys::fuzz_target;
use merge::checkpoint::Checkpoint;
use merge::protocol::{Container, ContainerKind};

/// The field one ordered list of frames renders, delivering each as a verified group.
fn replay(frames: &[&[u8]]) -> Option<(Vec<Option<String>>, merge::Engine)> {
    let groups: Vec<_> = frames
        .iter()
        .map(|frame| merge::decode_group(frame).ok())
        .collect::<Option<_>>()?;
    let first = groups.first()?;
    let root = [Container {
        id: String::new(),
        kind: ContainerKind::Map,
    }];
    let mut engine = merge::Engine::new(&first.epoch, &root)
        .ok()?
        .scoped(first.lineage);
    let verdicts = groups
        .iter()
        .map(|group| {
            let _ = engine.deliver(group);
            engine
                .refusal(&group.id)
                .map(|refusal| format!("{refusal:?}"))
        })
        .collect();
    Some((verdicts, engine))
}

// Arbitrary, mutated, and truncated checkpoint pages decode to a typed refusal or to exactly the
// frames they spell, and the field those frames render is the one replaying them one update at a
// time renders: no panic, no second spelling, no silent divergence.
fuzz_target!(|data: &[u8]| {
    let Ok(checkpoint) = Checkpoint::decode(data) else {
        return;
    };
    assert_eq!(checkpoint.encode(), data, "a checkpoint has one spelling");
    let frames = checkpoint.frames();

    let mut boundaries = vec![0usize];
    for frame in frames {
        boundaries.push(boundaries.last().copied().unwrap_or(0) + 4 + frame.len());
    }
    let step = (data.len() / 16).max(1);
    for cut in (0..data.len())
        .step_by(step)
        .chain([data.len().saturating_sub(1)])
    {
        let prefix = Checkpoint::decode(&data[..cut]);
        match boundaries.iter().position(|&at| at == cut) {
            Some(count) => assert_eq!(
                prefix.as_ref().map(Checkpoint::frames),
                Ok(&frames[..count]),
                "a page cut at a frame boundary is that prefix"
            ),
            None => assert!(prefix.is_err(), "a page cut inside a frame is refused"),
        }
    }

    if let Ok(update) = merge::Update::decode(data) {
        if update.frames().len() > 1 {
            assert_eq!(
                update.frames(),
                frames,
                "an update of many frames is its checkpoint"
            );
        }
    }
    let Some((verdicts, whole)) = replay(frames) else {
        return;
    };
    let mut one_by_one = Vec::new();
    let mut last = None;
    for count in 1..=frames.len() {
        let Some((prefix, engine)) = replay(&frames[..count]) else {
            return;
        };
        assert_eq!(
            prefix[..],
            verdicts[..count],
            "a verdict never depends on what follows"
        );
        one_by_one.push(prefix.last().cloned().flatten());
        last = Some(engine);
    }
    if let Some(engine) = last {
        assert_eq!(engine.observe(), whole.observe());
        assert_eq!(engine.context_root(), whole.context_root());
    }
});
