//! A state image installs the field its history renders: installed whole, or installed at a cut
//! and then handed the rest of the history, each later group having learned what its witness names
//! below the cut. Images are drawn as a fold writes them for a field whose every operation it
//! keeps (a sequence, a text without marks, a tree, each of plain values), by
//! `Engine::image` over a drawn history.

use crate::history;

use hegel::generators as gs;
use hegel::{tuples, Generator, Hegel, TestCase};
use merge::{
    decode_group,
    image::{Bound, Fact, Image, Learned, Window, IMAGE_TAG},
    protocol::{Container, ContainerKind},
    testkit::{Edit, History, Step},
    Engine, WireError,
};

const ROOTS: [ContainerKind; 3] = [
    ContainerKind::Sequence,
    ContainerKind::Text,
    ContainerKind::Tree,
];

fn root(kind: ContainerKind) -> [Container; 1] {
    [Container {
        id: String::new(),
        kind,
    }]
}

/// A drawn history whose every value is plain and whose text edits insert or retract, never mark:
/// what an image keeps every operation of.
fn frames(tc: &TestCase, kind: ContainerKind) -> Vec<Vec<u8>> {
    let drawn = tc.draw(
        gs::vecs(tuples!(
            gs::integers::<u8>(),
            gs::integers::<u8>(),
            gs::vecs(tuples!(
                gs::integers::<u8>(),
                gs::integers::<u8>(),
                gs::integers::<u8>(),
                gs::integers::<u8>(),
                gs::integers::<u8>(),
            ))
            .min_size(1)
            .max_size(3),
        ))
        .min_size(1)
        .max_size(12),
    );
    let steps: Vec<Step> = drawn
        .into_iter()
        .map(|(author, peer, edits)| {
            Step(
                author,
                peer,
                edits
                    .into_iter()
                    .map(|(target, action, a, b, value)| {
                        let action = if kind == ContainerKind::Text {
                            action % 2
                        } else {
                            action
                        };
                        Edit(target, action, a, b, value % 160)
                    })
                    .collect(),
            )
        })
        .collect();
    History::new(kind)
        .scoped([7; 32])
        .author(&steps)
        .into_iter()
        .flatten()
        .collect()
}

fn replayed(kind: ContainerKind, frames: &[Vec<u8>]) -> Engine {
    let mut engine = Engine::new(&root(kind))
        .expect("an empty field")
        .scoped([7; 32]);
    for frame in frames {
        engine
            .deliver(&decode_group(frame).expect("an authored frame decodes"))
            .expect("a group delivers");
    }
    engine
}

fn carried(frames: &[Vec<u8>]) -> Vec<&[u8]> {
    frames.iter().map(Vec::as_slice).collect()
}

#[test]
fn an_image_installs_the_field_its_history_renders() {
    Hegel::new(|tc: TestCase| {
        let kind = tc.draw(gs::sampled_from(ROOTS.to_vec()).print_as_debug());
        let frames = frames(&tc, kind);
        let whole = replayed(kind, &frames);
        let image = whole.image(&carried(&frames), tc.draw(gs::booleans()));
        let installed = Engine::install(&root(kind), &image).expect("an image installs");
        assert_eq!(installed.observe(), whole.observe());
        assert_eq!(installed.lineage(), [7; 32]);
        let mut again = whole.clone();
        for frame in &frames {
            let group = decode_group(frame).expect("an authored frame decodes");
            assert!(installed.applied(&group.id), "{} was not placed", group.id);
            again
                .deliver(&group)
                .expect("an applied group delivers again");
            assert_eq!(again.refusal(&group.id), None, "{} refused again", group.id);
        }
        assert_eq!(again.observe(), whole.observe(), "a group applied twice");
    })
    .settings(history::settings(200))
    .run();
}

/// A replica standing on an image of a prefix takes every later group, each judged by its own
/// witness: once it has learned the facts the witness names below the cut, whether the image
/// carried them or a learned section brought them beside the frame.
#[test]
fn an_image_at_a_cut_takes_the_rest_of_its_history() {
    Hegel::new(|tc: TestCase| {
        let kind = tc.draw(gs::sampled_from(ROOTS.to_vec()).print_as_debug());
        let frames = frames(&tc, kind);
        let cut = tc.draw(gs::integers::<usize>().max_value(frames.len()));
        let carries = tc.draw(gs::booleans());
        let whole = replayed(kind, &frames);
        let prefix = replayed(kind, &frames[..cut]);
        let image = prefix.image(&carried(&frames[..cut]), carries);
        let mut installed = Engine::install(&root(kind), &image).expect("an image installs");
        let before = installed.observe();
        for frame in &frames[..cut] {
            let group = decode_group(frame).expect("an authored frame decodes");
            installed
                .deliver(&group)
                .expect("a placed group delivers again");
            assert_eq!(installed.refusal(&group.id), None);
            assert!(installed.applied(&group.id));
        }
        assert_eq!(
            installed.observe(),
            before,
            "a group below the cut was placed twice"
        );
        for frame in &frames[cut..] {
            let group = decode_group(frame).expect("an authored frame decodes");
            if !carries {
                let section = whole.learned_for(&group);
                let learned = Learned::decode(&section).expect("a learned section decodes");
                assert_eq!(learned.encode(), section);
                if let Some((root, summary)) = learned.contexts.first() {
                    let mut forged = *root;
                    forged[0] ^= 1;
                    assert_eq!(
                        installed
                            .clone()
                            .learn(&[], &[(forged, summary)], &learned.nodes),
                        Err(merge::Refusal::ContextMismatch),
                        "a context filed under another root was learned"
                    );
                }
                installed
                    .learn(&learned.facts, &learned.contexts, &learned.nodes)
                    .expect("what a witness names is learned");
            }
            installed.deliver(&group).expect("a later group delivers");
            assert!(installed.applied(&group.id), "{} waits", group.id);
        }
        assert_eq!(installed.observe(), whole.observe());
    })
    .settings(history::settings(200))
    .run();
}

/// A group below the cut that the image does not carry (the fold dropped every operation it
/// wrote) is placed already: delivered again, it is applied and changes nothing.
#[test]
fn a_group_below_the_cut_the_image_dropped_delivers_as_nothing() {
    Hegel::new(|tc: TestCase| {
        let kind = tc.draw(gs::sampled_from(ROOTS.to_vec()).print_as_debug());
        let frames = frames(&tc, kind);
        let groups: Vec<_> = frames
            .iter()
            .map(|frame| decode_group(frame).expect("an authored frame decodes"))
            .collect();
        let latest = |at: usize| {
            groups[at + 1..]
                .iter()
                .all(|later| later.actor_id != groups[at].actor_id)
        };
        let kept: Vec<Vec<u8>> = (0..frames.len())
            .filter(|&at| latest(at))
            .map(|at| frames[at].clone())
            .collect();
        let whole = replayed(kind, &frames);
        let image = whole.image(&carried(&kept), false);
        let mut installed = Engine::install(&root(kind), &image).expect("an image installs");
        let before = installed.observe();
        for (at, group) in groups.iter().enumerate().filter(|(at, _)| !latest(*at)) {
            assert!(installed.applied(&group.id), "{at} is not below the cut");
            installed.deliver(group).expect("a dropped group delivers");
            assert_eq!(installed.refusal(&group.id), None);
        }
        assert_eq!(installed.observe(), before, "a dropped group was placed");
    })
    .settings(history::settings(200))
    .run();
}

/// A group named below the cut without its facts waits for them, and lands once they arrive.
#[test]
fn a_group_waits_for_the_facts_its_witness_names_below_the_cut() {
    let mut waited = 0;
    Hegel::new(|tc: TestCase| {
        let kind = tc.draw(gs::sampled_from(ROOTS.to_vec()).print_as_debug());
        let frames = frames(&tc, kind);
        let whole = replayed(kind, &frames);
        let Some(cut) = (1..frames.len()).find(|&cut| {
            let group = decode_group(&frames[cut]).expect("an authored frame decodes");
            let named = Learned::decode(&whole.learned_for(&group))
                .expect("a learned section decodes")
                .facts;
            let image = replayed(kind, &frames[..cut]).image(&carried(&frames[..cut]), false);
            let clock = Image::decode(&image).expect("an image decodes").clock;
            named.iter().any(|fact| !clock.contains(fact))
        }) else {
            tc.reject();
        };
        let prefix = replayed(kind, &frames[..cut]);
        let image = prefix.image(&carried(&frames[..cut]), false);
        let mut installed = Engine::install(&root(kind), &image).expect("an image installs");
        let group = decode_group(&frames[cut]).expect("an authored frame decodes");
        installed.deliver(&group).expect("a group is held");
        assert!(
            !installed.applied(&group.id),
            "{} landed unlearned",
            group.id
        );
        let bytes = whole.learned_for(&group);
        let section = Learned::decode(&bytes).expect("a learned section decodes");
        installed
            .learn(&section.facts, &section.contexts, &section.nodes)
            .expect("what a witness names is learned");
        assert!(installed.applied(&group.id), "{} still waits", group.id);
        waited += 1;
    })
    .settings(history::settings(200))
    .run();
    assert!(waited > 0, "no drawn group named a fact below the cut");
}

/// An image re-encoded with what it already holds is the same bytes; learning facts it lacks
/// carries each once, and every image decodes to what it was written from.
#[test]
fn an_image_reencodes_byte_for_byte_and_learns_each_fact_once() {
    Hegel::new(|tc: TestCase| {
        let kind = tc.draw(gs::sampled_from(ROOTS.to_vec()).print_as_debug());
        let frames = frames(&tc, kind);
        let whole = replayed(kind, &frames);
        let bare = whole.image(&carried(&frames), false);
        let full = whole.image(&carried(&frames), true);
        let decoded = Image::decode(&bare).expect("an image decodes");
        assert_eq!(decoded.with_learned(&[], &[], &[]), bare);
        assert_eq!(decoded.lineage, [7; 32]);
        assert_eq!(decoded.groups.len(), frames.len());
        let heights: Vec<_> = decoded
            .groups
            .iter()
            .map(|kept| (kept.height, kept.group.id.clone()))
            .collect();
        assert!(heights.windows(2).all(|pair| pair[0].0 <= pair[1].0));
        let complete = Image::decode(&full).expect("an image decodes");
        assert_eq!(complete.clock, decoded.clock);
        let learned = Learned {
            facts: complete.learned.clone(),
            contexts: complete.contexts.clone(),
            nodes: complete.nodes.clone(),
        };
        let relearned = decoded.with_learned(&learned.facts, &learned.contexts, &learned.nodes);
        let reread = Image::decode(&relearned).expect("an image decodes");
        assert_eq!(reread.clock, complete.clock);
        assert_eq!(reread.learned, complete.learned);
        let mut contexts = reread.contexts.clone();
        let mut filed = complete.contexts.clone();
        contexts.sort_unstable();
        filed.sort_unstable();
        assert_eq!(contexts, filed);
        let mut nodes = reread.nodes.clone();
        let mut expected = complete.nodes.clone();
        nodes.sort_unstable();
        expected.sort_unstable();
        assert_eq!(nodes, expected);
        assert_eq!(reread.groups.len(), complete.groups.len());
        assert_eq!(reread.counts, complete.counts);
        let twice = reread.with_learned(&learned.facts, &learned.contexts, &learned.nodes);
        assert_eq!(twice, relearned);
        let clocked = decoded.with_learned(&decoded.clock, &[], &[]);
        assert_eq!(clocked, bare, "a clock fact is learned again");
    })
    .settings(history::settings(100))
    .run();
}

fn fact(actor: u8, counter: u64, cut: Option<u8>) -> Fact {
    Fact {
        actor: [actor; 16],
        counter,
        height: counter + 1,
        cut: cut.map(|byte| [byte; 32]),
    }
}

/// An image or a learned section spells exactly one value: any truncation, trailing byte, unknown
/// tag or clock out of order is refused.
#[test]
fn an_image_refuses_every_misspelling() {
    Hegel::new(|tc: TestCase| {
        let kind = tc.draw(gs::sampled_from(ROOTS.to_vec()).print_as_debug());
        let frames = frames(&tc, kind);
        let whole = replayed(kind, &frames);
        let image = whole.image(&carried(&frames), tc.draw(gs::booleans()));
        let length = tc.draw(gs::integers::<usize>().max_value(image.len() - 1));
        assert!(Image::decode(&image[..length]).is_err());
        let mut trailing = image.clone();
        trailing.push(0);
        assert_eq!(
            Image::decode(&trailing).err(),
            Some(WireError::TrailingBytes)
        );
        let mut tagged = image;
        tagged[0] = IMAGE_TAG + 1;
        assert_eq!(Image::decode(&tagged).err(), Some(WireError::UnknownTag));
    })
    .settings(history::settings(100))
    .run();
    let clock = |facts: Vec<Fact>| {
        let mut bytes = vec![IMAGE_TAG];
        bytes.extend_from_slice(&[0; 32]);
        bytes.extend(
            Learned {
                facts,
                contexts: Vec::new(),
                nodes: Vec::new(),
            }
            .encode(),
        );
        bytes.extend([0, 0, 0]);
        bytes
    };
    let ascending = clock(vec![fact(1, 0, None), fact(2, 3, Some(9))]);
    let decoded = Image::decode(&ascending).expect("an ascending clock decodes");
    assert_eq!(decoded.clock, vec![fact(1, 0, None), fact(2, 3, Some(9))]);
    for misordered in [
        vec![fact(2, 0, None), fact(1, 0, None)],
        vec![fact(1, 0, None), fact(1, 1, None)],
    ] {
        assert_eq!(
            Image::decode(&clock(misordered)).err(),
            Some(WireError::NonCanonical)
        );
    }
    let mut cut = clock(vec![fact(1, 0, None)]);
    cut[1 + 32 + 1 + 16 + 2] = 0x02;
    assert_eq!(Image::decode(&cut).err(), Some(WireError::UnknownTag));
    let learned = Learned {
        facts: vec![fact(3, 1, Some(4))],
        contexts: vec![([5; 32], &[1, 2][..])],
        nodes: vec![&[6][..]],
    };
    let bytes = learned.encode();
    assert_eq!(Learned::decode(&bytes), Ok(learned.clone()));
    assert!(!learned.is_empty());
    assert!(Learned::default().is_empty());
    for partial in [
        Learned {
            facts: learned.facts.clone(),
            ..Learned::default()
        },
        Learned {
            contexts: learned.contexts.clone(),
            ..Learned::default()
        },
        Learned {
            nodes: learned.nodes.clone(),
            ..Learned::default()
        },
    ] {
        assert!(!partial.is_empty());
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert_eq!(Learned::decode(&extra), Err(WireError::TrailingBytes));
    for length in 0..bytes.len() {
        assert!(Learned::decode(&bytes[..length]).is_err());
    }
}

/// One group of one inserted run, as a text history authors it: its 24-byte identity and its one
/// operation as the frame spells it.
fn inserted() -> ([u8; 24], Vec<u8>) {
    let frame = History::new(ContainerKind::Text)
        .scoped([7; 32])
        .author(&[Step(0, 0, vec![Edit(0, 0, 0, 0, 5)])])
        .into_iter()
        .flatten()
        .next()
        .expect("an insert authors a group");
    let id = frame[4..28].try_into().expect("a group identity");
    let operation = merge::testkit::operations(&frame).expect("an authored frame")[0].to_vec();
    (id, operation)
}

/// An image of the groups `groups` (identity, height, its one operation's window) and the counts
/// `counts`, each spelled after its count.
fn spelled(groups: &[([u8; 24], u8, &[u8])], counts: &[u8]) -> Vec<u8> {
    let (_, operation) = inserted();
    let mut bytes = vec![IMAGE_TAG];
    bytes.extend_from_slice(&[7; 32]);
    bytes.extend([0, 0, 0, u8::try_from(groups.len()).expect("a few groups")]);
    for (id, height, window) in groups {
        bytes.extend_from_slice(id);
        bytes.extend([
            *height,
            1,
            0,
            u8::try_from(operation.len()).expect("a short operation"),
        ]);
        bytes.extend_from_slice(&operation);
        bytes.extend_from_slice(window);
    }
    bytes.extend_from_slice(counts);
    bytes.push(0);
    bytes
}

fn scalar(byte: u8) -> [u8; 28] {
    let mut scalar = [0; 28];
    scalar[..16].copy_from_slice(&[0xaa; 16]);
    scalar[27] = byte;
    scalar
}

/// Every window, bound and count spelling decodes to what it spells, and a tag outside each
/// grammar is refused.
#[test]
fn an_image_decodes_every_window_bound_and_count_it_spells() {
    let (id, _) = inserted();
    let name = |byte: u8| {
        let bytes = [&[0x03, 0x01][..], &scalar(byte), &[0x00]].concat();
        match &Image::decode(&spelled(&[(id, 0, &bytes)], &[0]))
            .expect("a window decodes")
            .groups[0]
            .windows[0]
            .1
        {
            Window::Span {
                start: Bound::Beside(name),
                end: Bound::Edge,
            } => name.clone(),
            other => panic!("{other:?}"),
        }
    };
    assert_ne!(name(1), name(2));
    let windows: [(&[u8], Option<Window>); 3] = [
        (&[0x00], None),
        (&[0x01], Some(Window::Skip)),
        (&[0x02], Some(Window::Named)),
    ];
    for (bytes, window) in windows {
        let spelling = spelled(&[(id, 0, bytes)], &[0]);
        let image = Image::decode(&spelling).expect("a window decodes");
        let group = &image.groups[0];
        assert_eq!(group.height, 0);
        assert_eq!(
            group.windows.first().map(|(_, window)| window.clone()),
            window
        );
        if let Some((operation, _)) = group.windows.first() {
            assert_eq!(*operation, format!("{}:0", group.group.id));
        }
    }
    let span = [&[0x03, 0x02][..], &scalar(1), &[0x01], &scalar(2)].concat();
    let spelling = spelled(&[(id, 0, &span)], &[0]);
    let image = Image::decode(&spelling).expect("a span decodes");
    assert_eq!(
        image.groups[0].windows[0].1,
        Window::Span {
            start: Bound::Holding(name(1)),
            end: Bound::Beside(name(2)),
        }
    );
    for refused in [&[0x04][..], &[0x03, 0x03], &[0x03, 0x00, 0x03]] {
        assert_eq!(
            Image::decode(&spelled(&[(id, 0, refused)], &[0])).err(),
            Some(WireError::UnknownTag)
        );
    }
    let counted = |counts: &[u8]| Image::decode(&spelled(&[], counts)).map(|image| image.counts);
    assert_eq!(
        counted(&[1, 0x00, 1, b'5']),
        Ok(vec![(String::new(), "5".to_owned())])
    );
    let operation = [
        &[1, 0x01][..],
        &id[..16],
        &[0; 8],
        &[0, 3],
        &[2, b'-', b'4'],
    ]
    .concat();
    let named = counted(&operation).expect("a container's count decodes");
    assert_eq!(named[0].1, "-4");
    assert!(named[0].0.ends_with(":0:3"), "{}", named[0].0);
    assert_eq!(counted(&[1, 0x02]).err(), Some(WireError::UnknownTag));
    assert_eq!(
        counted(&[1, 0x00, 1, 0xff]).err(),
        Some(WireError::InvalidUtf8)
    );
    let mut later = id;
    later[23] += 1;
    let spelling = spelled(&[(id, 0, &[0]), (later, 0, &[0]), (id, 1, &[0])], &[0]);
    let ordered =
        Image::decode(&spelling).expect("groups ascending by height then identity decode");
    assert_eq!(ordered.groups.len(), 3);
    for misordered in [
        [(later, 0, &[0][..]), (id, 0, &[0][..])],
        [(id, 1, &[0][..]), (later, 0, &[0][..])],
        [(id, 0, &[0][..]), (id, 0, &[0][..])],
    ] {
        assert_eq!(
            Image::decode(&spelled(&misordered, &[0])).err(),
            Some(WireError::NonCanonical)
        );
    }
}

/// A group the engine already holds, withheld or applied, is not judged again when delivered
/// again: delivery examines nothing and changes nothing.
#[test]
fn a_group_delivered_again_is_not_judged_again() {
    Hegel::new(|tc: TestCase| {
        let kind = tc.draw(gs::sampled_from(ROOTS.to_vec()).print_as_debug());
        let frames = frames(&tc, kind);
        let groups: Vec<_> = frames
            .iter()
            .map(|frame| decode_group(frame).expect("an authored frame decodes"))
            .collect();
        let mut engine = Engine::new(&root(kind))
            .expect("an empty field")
            .scoped([7; 32]);
        let last = groups.last().expect("a drawn history authors a group");
        engine.deliver(last).expect("a group delivers");
        let examined = engine.groups_examined();
        engine.deliver(last).expect("a held group delivers again");
        assert_eq!(
            engine.groups_examined(),
            examined,
            "a withheld group was judged again"
        );
        for group in &groups {
            engine.deliver(group).expect("a group delivers");
        }
        let examined = engine.groups_examined();
        let rendered = engine.observe();
        for group in &groups {
            engine
                .deliver(group)
                .expect("an applied group delivers again");
        }
        assert_eq!(
            engine.groups_examined(),
            examined,
            "an applied group was judged again"
        );
        assert_eq!(engine.observe(), rendered);
    })
    .settings(history::settings(200))
    .run();
}

/// An image drops the operation that published a container once a later assignment replaced it,
/// keeping the container's create and contents: installed, the container is dormant, its owner
/// path ends at the dropped publication, and the field renders and derives its changes as the
/// history does.
#[test]
fn a_container_whose_publication_an_image_dropped_is_dormant() {
    let frames: Vec<Vec<u8>> = History::new(ContainerKind::Map)
        .scoped([7; 32])
        .author(&[
            Step(0, 0, vec![Edit(0, 0, 0, 0, 164), Edit(1, 0, 1, 0, 8)]),
            Step(0, 0, vec![Edit(0, 0, 0, 0, 8)]),
        ])
        .into_iter()
        .flatten()
        .collect();
    assert_eq!(frames.len(), 2, "both groups author");
    let whole = replayed(ContainerKind::Map, &frames);
    let published = decode_group(&frames[0]).expect("an authored frame decodes");
    let image = whole.image_eliding(&carried(&frames), true, &[format!("{}:1", published.id)]);
    let installed = Engine::install(&root(ContainerKind::Map), &image).expect("an image installs");
    assert_eq!(installed.observe(), whole.observe());
    let derived = |engine: &Engine| engine.changes().whole().map(|_| ());
    assert_eq!(
        derived(&installed),
        Ok(()),
        "a dormant container's owner path failed"
    );
    assert_eq!(derived(&whole), Ok(()));
}
