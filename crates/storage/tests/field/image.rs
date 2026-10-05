//! A device field standing on a pulled state image reads as the history behind it: installed into
//! an empty field, rebased under a field that holds groups, taking every later group once it has
//! learned what that group's witness names below the cut, and surviving its own checkpoint.
//! Images are drawn by `merge::Engine::image` over a drawn text history, whose every operation an
//! image keeps.

use merge::image::{Image, Learned};
use merge::{decode_group, protocol::Container, protocol::ContainerKind, Engine, Refusal};
use storage::testkit::field::MergeField;
use storage::{MergeFieldKind, StorageError};

use crate::support;

const LINEAGE: [u8; 32] = [3; 32];
const TEXT: MergeFieldKind = MergeFieldKind::Text;
/// The leading byte of a field's stored bytes when it stands on an image.
const BASED: u8 = 0x04;

fn replayed(frames: &[Vec<u8>]) -> Engine {
    let mut engine = Engine::new(&[Container {
        id: String::new(),
        kind: ContainerKind::Text,
    }])
    .expect("an empty field")
    .scoped(LINEAGE);
    for frame in frames {
        engine
            .deliver(&decode_group(frame).expect("an authored frame decodes"))
            .expect("a group delivers");
    }
    engine
}

fn image(frames: &[Vec<u8>], learned: bool) -> Vec<u8> {
    let carried: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
    replayed(frames).image(&carried, learned)
}

fn field() -> MergeField {
    MergeField::default().scoped(LINEAGE)
}

fn held(frames: &[Vec<u8>]) -> MergeField {
    let mut field = field();
    for frame in frames {
        field.admit(TEXT, frame).expect("a frame admits");
    }
    field
}

fn value(field: &MergeField) -> serde_json::Value {
    field.value_json(TEXT).expect("the field reads")
}

/// `frames` past an image's cut, each admitted once the field learned what its witness names.
fn take(field: &mut MergeField, whole: &Engine, frames: &[Vec<u8>]) {
    for frame in frames {
        let group = decode_group(frame).expect("an authored frame decodes");
        field
            .learn_encoded(TEXT, &whole.learned_for(&group))
            .expect("a learned section learns");
        field.admit(TEXT, frame).expect("a later frame admits");
    }
}

/// What a field keeps beside its image after learning `sections` in order: each fact, context
/// (by root) and node once, in the order first learned; `None` when that is nothing.
fn kept(sections: &[Vec<u8>]) -> Option<Vec<u8>> {
    let mut kept = Learned::default();
    let decoded: Vec<Learned<'_>> = sections
        .iter()
        .map(|section| Learned::decode(section).expect("a learned section decodes"))
        .collect();
    for learned in &decoded {
        for fact in &learned.facts {
            if !kept.facts.contains(fact) {
                kept.facts.push(*fact);
            }
        }
        for context in &learned.contexts {
            if !kept.contexts.iter().any(|(root, _)| *root == context.0) {
                kept.contexts.push(*context);
            }
        }
        for node in &learned.nodes {
            if !kept.nodes.contains(node) {
                kept.nodes.push(node);
            }
        }
    }
    (!kept.is_empty()).then(|| kept.encode())
}

/// The image a field's stored bytes stand it on: `0x04 ‖ vu32 length ‖ image ‖ frames`.
fn stored_image(stored: &[u8]) -> Vec<u8> {
    assert_eq!(stored.first(), Some(&BASED));
    let mut reader = merge::bytes::Reader::new(&stored[1..]);
    let length = usize::try_from(reader.vu32().expect("a length")).expect("a length");
    reader.take(length).expect("the image").to_vec()
}

#[test]
fn an_installed_image_reads_as_its_history() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let frames = support::history::text(&tc, LINEAGE);
        let learned = tc.draw(hegel::generators::booleans());
        let bytes = image(&frames, learned);
        let mut installed = field();
        installed
            .install_image(TEXT, &bytes)
            .expect("an image installs into an empty field");
        assert_eq!(value(&installed), value(&held(&frames)));
        assert_eq!(installed.groups(), 0);
        assert_eq!(installed.learned(), None);
        assert!(
            installed.install_image(TEXT, &bytes).is_err(),
            "an image installed over an image"
        );
        assert!(
            held(&frames[..1]).install_image(TEXT, &bytes).is_err(),
            "an image installed over held groups"
        );
        let foreign = MergeField::default()
            .scoped([4; 32])
            .install_image(TEXT, &bytes);
        assert!(
            matches!(
                foreign,
                Err(StorageError::Inadmissible(Refusal::ForeignField))
            ),
            "{foreign:?}"
        );
        let stored = installed.checkpoint_bytes().expect("a field stores");
        assert_eq!(stored.first(), Some(&BASED));
        for hydrated in [true, false] {
            let mut again = field();
            if hydrated {
                again.admit_hydrated(TEXT, &stored)
            } else {
                again.admit_checkpoint(TEXT, &stored)
            }
            .expect("a stored field reopens");
            assert_eq!(value(&again), value(&installed));
            assert_eq!(again.checkpoint_bytes().ok(), Some(stored.clone()));
        }
        let mut bare = field();
        bare.admit_image(TEXT, &bytes)
            .expect("a pulled image installs into an empty field");
        assert_eq!(value(&bare), value(&installed));
    })
    .settings(support::settings(100))
    .run();
}

/// A field standing on an image of a prefix takes the rest of the history, learning beside each
/// frame what its witness names below the cut; what it learned is kept beside the image, so its
/// stored bytes and its learned section each stand a fresh field on the same state.
#[test]
fn a_field_on_an_image_takes_the_rest_and_keeps_what_it_learned() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let frames = support::history::text(&tc, LINEAGE);
        let cut = tc.draw(hegel::generators::integers::<usize>().max_value(frames.len()));
        let whole = replayed(&frames);
        let prefix = image(&frames[..cut], false);
        let mut installed = field();
        installed
            .install_image(TEXT, &prefix)
            .expect("an image installs");
        for frame in &frames[..cut] {
            installed
                .admit(TEXT, frame)
                .expect("a frame below the cut admits");
        }
        assert_eq!(
            installed.groups(),
            0,
            "a frame below the cut was held again"
        );
        let sections: Vec<Vec<u8>> = frames[cut..]
            .iter()
            .map(|frame| whole.learned_for(&decode_group(frame).expect("an authored frame")))
            .collect();
        take(&mut installed, &whole, &frames[cut..]);
        assert_eq!(value(&installed), value(&held(&frames)));
        assert_eq!(installed.groups(), frames.len() - cut);
        assert_eq!(installed.learned(), kept(&sections));
        let stored = installed.checkpoint_bytes().expect("a field stores");
        let image_bytes = stored_image(&stored);
        let stood = Image::decode(&image_bytes).expect("the stored image decodes");
        let base = Image::decode(&prefix).expect("the image decodes");
        for section in &sections {
            let learned = Learned::decode(section).expect("a learned section decodes");
            for fact in &learned.facts {
                assert!(
                    base.clock.contains(fact) || stood.learned.contains(fact),
                    "a learned fact was not stored"
                );
            }
            for context in &learned.contexts {
                assert!(
                    stood.contexts.contains(context),
                    "a learned context was not stored"
                );
            }
            for node in &learned.nodes {
                assert!(stood.nodes.contains(node), "a learned node was not stored");
            }
        }
        for hydrated in [true, false] {
            let mut again = field();
            if hydrated {
                again.admit_hydrated(TEXT, &stored)
            } else {
                again.admit_checkpoint(TEXT, &stored)
            }
            .expect("a stored field reopens");
            assert_eq!(value(&again), value(&installed));
            assert_eq!(again.groups(), frames.len() - cut);
        }
        let mut relearned = field();
        relearned
            .install_image(TEXT, &prefix)
            .expect("an image installs");
        if let Some(learned) = installed.learned() {
            relearned
                .learn_encoded(TEXT, &learned)
                .expect("a learned section learns");
            assert_eq!(relearned.learned(), Some(learned));
        }
        for frame in &frames[cut..] {
            relearned.admit(TEXT, frame).expect("a later frame admits");
        }
        assert_eq!(value(&relearned), value(&installed));
    })
    .settings(support::settings(100))
    .run();
}

/// A group named below the cut without its facts is withheld until the field learns them, and a
/// field standing on no image learns nothing.
#[test]
fn a_field_withholds_a_group_until_it_learns_its_witness() {
    let mut waited = 0;
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let frames = support::history::text(&tc, LINEAGE);
        let whole = replayed(&frames);
        let unlearned = |cut: usize| {
            let mut field = field();
            field
                .install_image(TEXT, &image(&frames[..cut], false))
                .expect("an image installs");
            field.admit(TEXT, &frames[cut]).expect("a frame is held");
            field
        };
        let Some(cut) =
            (1..frames.len()).find(|&cut| value(&unlearned(cut)) != value(&held(&frames[..=cut])))
        else {
            tc.reject();
        };
        let mut field = unlearned(cut);
        let group = decode_group(&frames[cut]).expect("an authored frame decodes");
        let section = whole.learned_for(&group);
        field
            .learn_encoded(TEXT, &section)
            .expect("a learned section learns");
        assert_eq!(value(&field), value(&held(&frames[..=cut])));
        assert!(field.learned().is_some());
        let mut plain = held(&frames[..cut]);
        plain
            .learn_encoded(TEXT, &section)
            .expect("a field on no image learns nothing");
        assert_eq!(plain.learned(), None);
        waited += 1;
    })
    .settings(support::settings(100))
    .run();
    assert!(waited > 0, "no drawn group named a fact below the cut");
}

/// A pulled image rebases a field that holds groups: the image stands in for every group below
/// its cut, and each held group past it is admitted again, so the field reads as the union.
#[test]
fn a_pulled_image_rebases_the_groups_a_field_holds() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let frames = support::history::text(&tc, LINEAGE);
        let cut = tc.draw(hegel::generators::integers::<usize>().max_value(frames.len()));
        let holding = tc.draw(hegel::generators::integers::<usize>().max_value(frames.len()));
        let through = cut.max(holding);
        let mut field = held(&frames[..holding]);
        if tc.draw(hegel::generators::booleans()) {
            field
                .admit_image(TEXT, &image(&frames[..cut], false))
                .expect("a pulled image rebases");
        } else {
            let mut stored = MergeField::default().scoped(LINEAGE);
            stored
                .install_image(TEXT, &image(&frames[..cut], false))
                .expect("an image installs");
            field
                .admit_checkpoint(TEXT, &stored.checkpoint_bytes().expect("a field stores"))
                .expect("a stored image rebases");
        }
        assert_eq!(value(&field), value(&held(&frames[..through])));
        assert_eq!(field.groups(), through - cut);
        take(&mut field, &replayed(&frames), &frames[through..]);
        assert_eq!(value(&field), value(&held(&frames)));
    })
    .settings(support::settings(100))
    .run();
}

/// Facts learned without a context (the groups stood on nothing new) are kept beside the image
/// as surely as facts with one: the field's learned section and its stored image carry them.
#[test]
fn a_field_keeps_facts_it_learns_without_contexts() {
    let mut learned_any = 0;
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let frames = support::history::text(&tc, LINEAGE);
        let cut = tc.draw(hegel::generators::integers::<usize>().max_value(frames.len()));
        let bare = image(&frames[..cut], false);
        let complete = image(&frames[..cut], true);
        let facts = Image::decode(&complete).expect("an image decodes").learned;
        if facts.is_empty() {
            tc.reject();
        }
        let mut installed = field();
        installed
            .install_image(TEXT, &bare)
            .expect("an image installs");
        let section = Learned {
            facts: facts.clone(),
            ..Learned::default()
        }
        .encode();
        installed
            .learn_encoded(TEXT, &section)
            .expect("facts alone learn");
        assert_eq!(installed.learned(), Some(section));
        let stored = installed.checkpoint_bytes().expect("a field stores");
        let stood = stored_image(&stored);
        assert_eq!(
            Image::decode(&stood)
                .expect("the stored image decodes")
                .learned,
            facts
        );
        learned_any += 1;
    })
    .settings(support::settings(100))
    .run();
    assert!(
        learned_any > 0,
        "no drawn prefix held a fact below its clock"
    );
}
