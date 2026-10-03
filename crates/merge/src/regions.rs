//! Drawn text documents written region by region, for the read-cost gates (AGENTS.md, "Read cost
//! laws").
//!
//! One drawn round — a base run and its sentinel, a hidden history inserted and retracted under
//! the base, then drawn inserts, retractions, marks, visibility controls and groups whose author
//! lags the one before — is written once per region, each region after the last one's sentinel.
//! No region anchors into another, so two documents of the same round differ only in how many
//! regions stand around the one a read looks at. Every group is a real frame authored through
//! [`Author`], so the device store admits the same bytes the engine does.

use std::sync::Arc;

use crate::{
    author::{operation_text, scalar_bytes},
    decode_group,
    protocol::{
        CanonicalValue, Container, ContainerKind, Group, MarkBoundaryAffinity, TextMarkAffinity,
    },
    scalar_text, Author, AuthorHistory, AuthoredGroup, ContainerId, EncodeError, Engine,
    GroupHeader, GroupId, ScalarId,
};

/// Visible scalars a region's base run writes before its sentinel.
pub const REGION_BASE: usize = 384;
/// Scalars a region inserts and retracts under its base: history no read may visit.
pub const REGION_HIDDEN: usize = 768;
const KEYS: [&str; 3] = ["bold", "link", "note"];
/// The writer every region's structure comes from, and one that lags it by a group.
const ACTORS: [[u8; 16]; 2] = [[0xaa; 16], [0x99; 16]];

/// One drawn step: what it does, its extent, where it lands, a key and affinities, and whether
/// its author lags the group before it.
pub type RegionStep = (u8, u8, u8, u8, bool);

struct Writer {
    engine: Engine,
    history: AuthorHistory,
    learned: usize,
    counter: u64,
}

/// What one round wrote.
pub struct Region {
    /// Every scalar the round inserted, in the order it inserted them, its base run first.
    pub scalars: Vec<ScalarId>,
    /// The base run's last scalar before its sentinel, where a keystroke lands.
    pub last: ScalarId,
    sentinel: ScalarId,
    /// The lead writer's groups of edits, which its visibility controls can name.
    groups: Vec<GroupId>,
}

impl Region {
    /// The region's first scalar.
    #[must_use]
    pub fn first(&self) -> &ScalarId {
        &self.scalars[0]
    }
}

/// A text written region by region, frame by frame.
pub struct Regions {
    root: ContainerKind,
    lineage: [u8; 32],
    writers: Vec<Writer>,
    frames: Vec<Vec<u8>>,
    text: Option<ContainerId>,
    written: Vec<Region>,
}

impl Regions {
    /// A text written into a field whose root is `root`: the text itself, or a map publishing it
    /// under `text`; every frame names `lineage`.
    #[must_use]
    pub fn new(root: ContainerKind, lineage: [u8; 32]) -> Self {
        Self {
            root,
            lineage,
            writers: ACTORS
                .iter()
                .map(|_| Writer {
                    engine: Self::engine(root, lineage),
                    history: AuthorHistory::from_groups([]),
                    learned: 0,
                    counter: 0,
                })
                .collect(),
            frames: Vec::new(),
            text: None,
            written: Vec::new(),
        }
    }

    /// `rounds` regions of the round `steps` draws.
    #[must_use]
    pub fn written(
        root: ContainerKind,
        lineage: [u8; 32],
        rounds: usize,
        steps: &[RegionStep],
    ) -> Self {
        let mut regions = Self::new(root, lineage);
        for _ in 0..rounds {
            regions.round(steps);
        }
        regions
    }

    /// An empty field's engine, as a reader holds it.
    #[must_use]
    pub fn engine(root: ContainerKind, lineage: [u8; 32]) -> Engine {
        Engine::new(
            "0",
            &[Container {
                id: String::new(),
                kind: root,
            }],
        )
        .expect("an empty field")
        .scoped(lineage)
    }

    /// Every frame, in the order it was written.
    #[must_use]
    pub fn frames(&self) -> &[Vec<u8>] {
        &self.frames
    }

    #[must_use]
    pub fn regions(&self) -> &[Region] {
        &self.written
    }

    /// The engine's name for the text container: the root, or the container the map publishes.
    #[must_use]
    pub fn container(&self) -> String {
        self.text
            .map_or_default(|container| operation_text(container.operation()))
    }

    /// The text container's identity when the map publishes it.
    #[must_use]
    pub fn text(&self) -> Option<ContainerId> {
        self.text
    }

    /// The engine's name for `scalar`.
    #[must_use]
    pub fn name(scalar: &ScalarId) -> String {
        scalar_bytes(scalar)
            .ok()
            .and_then(|raw| scalar_text(&raw))
            .expect("an authored scalar has a name")
    }

    /// Insert one scalar at the end of region `region`'s base run, after every frame so far: a
    /// write a read can follow. Its frame is kept like any other, and returned.
    pub fn keystroke(&mut self, region: usize) -> Vec<u8> {
        let last = self.written[region].last;
        self.write(0, false, |author, text| {
            author
                .text_insert(text.as_ref(), Some(&last), "k")
                .map(drop)
        })
        .expect("a keystroke lands");
        self.frames.last().cloned().unwrap_or_default()
    }

    /// Write one region of `steps` after the last region's sentinel.
    pub fn round(&mut self, steps: &[RegionStep]) {
        let after = self.written.last().map(|region| region.sentinel);
        let created = self.text.is_none() && self.root == ContainerKind::Map;
        let mut inserted = Vec::new();
        let base = self.write(0, false, |author, text| {
            let text = if created {
                let container = author.container_create(ContainerKind::Text)?;
                let value = author.container_value(&container)?;
                author.map_assign(None, "text", value)?;
                Some(container)
            } else {
                text
            };
            inserted = author
                .text_insert(text.as_ref(), after.as_ref(), "b".repeat(REGION_BASE + 1))?
                .scalars;
            Ok(text)
        });
        let (base, text) = base.expect("a region's base run is written");
        self.text = text;
        let mut region = Region {
            last: inserted[REGION_BASE - 1],
            sentinel: inserted[REGION_BASE],
            scalars: inserted[..REGION_BASE].to_vec(),
            groups: vec![base],
        };
        let mut hidden = Vec::new();
        let anchor = region.scalars[REGION_BASE / 2];
        let (group, ()) = self
            .write(0, false, |author, text| {
                hidden = author
                    .text_insert(text.as_ref(), Some(&anchor), "h".repeat(REGION_HIDDEN))?
                    .scalars;
                Ok(())
            })
            .expect("a region's hidden history is written");
        region.groups.push(group);
        for run in hidden.chunks(256) {
            if let Some((group, ())) = self.write(0, false, |author, text| {
                author.text_retract(text.as_ref(), run).map(drop)
            }) {
                region.groups.push(group);
            }
        }
        let mut known = region.scalars.len();
        for step in steps {
            let before = region.scalars.len();
            self.step(&mut region, *step, known);
            known = before;
        }
        self.written.push(region);
    }

    fn step(
        &mut self,
        region: &mut Region,
        (action, extent, at, detail, lag): RegionStep,
        known: usize,
    ) {
        let who = usize::from(lag);
        let reach = if lag { known } else { region.scalars.len() };
        let pick = |byte: u8| usize::from(byte) * reach / 256;
        let from = pick(at);
        let run = region.scalars[from..(from + 1 + usize::from(extent % 64)).min(reach)].to_vec();
        let affinity = |bit: u8| {
            if detail & bit == 0 {
                MarkBoundaryAffinity::Fixed
            } else {
                MarkBoundaryAffinity::Expand
            }
        };
        let written = match action % 5 {
            0 | 1 => {
                let mut scalars = Vec::new();
                let anchor = region.scalars[from];
                let length = 1 + usize::from(extent % 48);
                let group = self.write(who, lag, |author, text| {
                    scalars = author
                        .text_insert(text.as_ref(), Some(&anchor), "x".repeat(length))?
                        .scalars;
                    Ok(())
                });
                region.scalars.extend(scalars);
                group
            }
            2 => self.write(who, lag, |author, text| {
                author.text_retract(text.as_ref(), &run).map(drop)
            }),
            3 => self.write(who, lag, |author, text| {
                author
                    .text_mark_assign(
                        text.as_ref(),
                        &run,
                        KEYS[usize::from(detail) % KEYS.len()],
                        CanonicalValue::Integer {
                            value: detail.to_string(),
                        },
                        TextMarkAffinity {
                            start: affinity(8),
                            end: affinity(16),
                        },
                    )
                    .map(drop)
            }),
            _ if lag => None,
            _ => {
                // The base run is never hidden: it places the region, and in a document it
                // publishes the text.
                let target = region.groups[1 + usize::from(at) * (region.groups.len() - 1) / 256];
                self.visibility(&target, extent % 3 == 0)
            }
        };
        // A visibility group is never a target: a control over a control is refused, and the
        // lead writer's chain would stall behind it.
        if let Some((group, ())) = written.filter(|_| who == 0 && action % 5 != 4) {
            region.groups.push(group);
        }
    }

    /// The group header `writer` authors its next group under.
    fn header(&self, writer: &Writer, who: usize) -> Option<GroupHeader> {
        Some(GroupHeader {
            actor: ACTORS[who],
            counter: writer.counter,
            epoch: 0,
            context_root: writer.engine.context_root()?,
            lineage: self.lineage,
            witness: writer
                .engine
                .context_witness(&ACTORS[who])
                .unwrap_or_default(),
        })
    }

    fn author(&self, writer: &Writer, who: usize) -> Option<Author> {
        Author::new(
            self.header(writer, who)?,
            self.root,
            Arc::new(writer.history.clone()),
        )
        .ok()
    }

    /// Author one group as writer `who`, having learned every frame but the last when it `lags`;
    /// `None`, writing nothing, when the edit is refused or empty.
    fn write<T>(
        &mut self,
        who: usize,
        lags: bool,
        edit: impl FnOnce(&mut Author, Option<ContainerId>) -> Result<T, EncodeError>,
    ) -> Option<(GroupId, T)> {
        let through = self.frames.len() - usize::from(lags && !self.frames.is_empty());
        Self::learn(&mut self.writers[who], &self.frames, through);
        let mut author = self.author(&self.writers[who], who)?;
        let result = edit(&mut author, self.text).ok()?;
        let authored = author.finish().ok()?;
        self.publish(who, &authored).map(|group| (group, result))
    }

    fn visibility(&mut self, target: &GroupId, visible: bool) -> Option<(GroupId, ())> {
        Self::learn(&mut self.writers[0], &self.frames, self.frames.len());
        let header = self.header(&self.writers[0], 0)?;
        let authored = AuthoredGroup::visibility(&header, target, visible).ok()?;
        self.publish(0, &authored).map(|group| (group, ()))
    }

    fn publish(&mut self, who: usize, authored: &AuthoredGroup) -> Option<GroupId> {
        let frame = authored.frame().to_vec();
        let group = decode_group(&frame).ok()?;
        if group.operations.is_empty() {
            return None;
        }
        self.frames.push(frame);
        self.writers[who].counter += 1;
        Self::learn(&mut self.writers[who], &self.frames, self.frames.len());
        assert!(
            self.writers[who].engine.applied(&group.id),
            "a written group applies, or every later group of its writer waits on it"
        );
        Some(authored.group_id)
    }

    /// Deliver to `writer` every frame before `through` it has not learned. A lagging writer that
    /// skipped a frame learns it the next time it catches up, so frames are learned in order.
    fn learn(writer: &mut Writer, frames: &[Vec<u8>], through: usize) {
        while writer.learned < through {
            let group: Group =
                decode_group(&frames[writer.learned]).expect("a written frame decodes");
            writer
                .engine
                .deliver(&group)
                .expect("a written group delivers");
            for operation in &group.operations {
                writer.history.record(operation);
            }
            writer.learned += 1;
        }
    }
}
