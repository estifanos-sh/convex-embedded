//! The venue tables and the upgrade, mix, position and share gates.

use std::path::Path;

use super::{
    Edit, Ends, Items, Push, Refused, edited, emptied, lists, moved, pair, seam, shifted, siblings,
    upgraded,
};

pub(super) type Listed = (u64, u64, u64);

pub(super) struct Withheld {
    pub(in super::super) online: Listed,
    pub(in super::super) offline: Listed,
    pub(in super::super) refused: u64,
}

pub(super) fn venue(item: &str, venue: &str, n: u32, few: &Withheld, many: &Withheld) -> bool {
    let mut pass = listing(
        item,
        &format!("online, {venue}"),
        n,
        few.online,
        many.online,
    );
    let offline = format!("offline, {venue}");
    pass &= listing(item, &offline, n, few.offline, many.offline);
    pass &= super::super::none(
        item,
        &format!("pages refused, {offline}"),
        "pages",
        u64::from(n),
        few.refused,
        many.refused,
    );
    pass
}

pub(super) fn listing(item: &str, venue: &str, n: u32, few: Listed, many: Listed) -> bool {
    let mut pass = true;
    for (name, unit, few, many) in [
        ("rows listed twice", "rows", few.0, many.0),
        ("rows missed", "rows", few.1, many.1),
        ("rows out of order", "steps back", few.2, many.2),
    ] {
        pass &= super::super::none(
            item,
            &format!("{name}, {venue}"),
            unit,
            u64::from(n),
            few,
            many,
        );
    }
    pass
}

pub(super) fn refusal(
    (item, foreign): (&str, &str),
    venue: &str,
    n: u32,
    few: &Refused,
    many: &Refused,
) -> bool {
    let mut pass = listing(item, venue, n, few.listed, many.listed);
    pass &= super::super::none(
        item,
        &format!("pages answering nothing, {venue}"),
        "pages",
        u64::from(n),
        few.loading,
        many.loading,
    );
    pass &= super::super::none(
        item,
        &format!("{foreign}, {venue}"),
        "rows",
        u64::from(n),
        few.foreign,
        many.foreign,
    );
    pass
}

pub(super) fn upgrades(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    pass &= venue(
        "Upgraded",
        "each withheld row held whole, a row inserted after the first",
        n,
        &upgraded(pack, &dir.join("upgraded-n"), n, Ends::one(Items::Plain))?,
        &upgraded(
            pack,
            &dir.join("upgraded-10n"),
            10 * n,
            Ends::one(Items::Plain),
        )?,
    );
    pass &= venue(
        "Stand",
        "each page's rows reversed, its first withheld and held whole, a row inserted after it",
        n,
        &upgraded(pack, &dir.join("reversed-n"), n, Ends::one(Items::Reversed))?,
        &upgraded(
            pack,
            &dir.join("reversed-10n"),
            10 * n,
            Ends::one(Items::Reversed),
        )?,
    );
    pass &= venue(
        "Stand",
        "each row wrapped, the page's last withheld and held whole, a row inserted after it",
        n,
        &upgraded(pack, &dir.join("boxed-n"), n, Ends::one(Items::Boxed))?,
        &upgraded(
            pack,
            &dir.join("boxed-10n"),
            10 * n,
            Ends::one(Items::Boxed),
        )?,
    );
    let few = moved(pack, &dir.join("moved-n"), n)?;
    let many = moved(pack, &dir.join("moved-10n"), 10 * n)?;
    pass &= refusal(
        ("Stand", "rows listed where they no longer stand"),
        "withheld end rows held whole, then moved offline by index key",
        n,
        &few,
        &many,
    );
    Ok(pass)
}

pub(super) fn mixes(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    let venues = [
        (
            "mixed",
            "each row joined to a carried row, the page's last withheld and held whole, a row inserted after it",
            Ends::one(Items::Mixed),
        ),
        (
            "own",
            "each page's last row inserted by this device and withheld, a row inserted after the first",
            Ends {
                own: true,
                ..Ends::one(Items::Plain)
            },
        ),
    ];
    for (name, venue_name, ends) in venues {
        pass &= venue(
            "Stand",
            venue_name,
            n,
            &upgraded(pack, &dir.join(format!("{name}-n")), n, ends)?,
            &upgraded(pack, &dir.join(format!("{name}-10n")), 10 * n, ends)?,
        );
    }
    let partial = Ends {
        withheld: 2,
        ..Ends::one(Items::Plain)
    };
    let few = upgraded(pack, &dir.join("partial-n"), n, partial)?;
    let many = upgraded(pack, &dir.join("partial-10n"), 10 * n, partial)?;
    let venue_name = "each page's last two rows withheld, the first of them held whole, a row inserted after the first";
    pass &= listing(
        "Stand",
        &format!("online, {venue_name}"),
        n,
        few.online,
        many.online,
    );
    pass &= listing(
        "Stand",
        &format!("offline, {venue_name}"),
        n,
        few.offline,
        many.offline,
    );
    println!(
        "stand {n} and {} rows, {venue_name}: {} and {} pages pending offline (docs/spec/queries/watches.yaml, Unreturned)",
        10 * n,
        few.refused,
        many.refused
    );
    let few = shifted(pack, &dir.join("shifted-n"), n)?;
    let many = shifted(pack, &dir.join("shifted-10n"), 10 * n)?;
    pass &= refusal(
        ("Stand", "rows listed where they no longer stand"),
        "offline, a withheld end row held whole moved by another device past the next page",
        n,
        &few,
        &many,
    );
    for (name, split, venue_name) in [
        (
            "split",
            true,
            "offline, the page after a withheld end row held whole split, the row moved by another device into its second half",
        ),
        (
            "twice",
            false,
            "offline, the page after a withheld end row held whole subscribed twice and one closed, the row moved by another device past it",
        ),
    ] {
        let few = seam(pack, &dir.join(format!("{name}-n")), n, split)?;
        let many = seam(pack, &dir.join(format!("{name}-10n")), 10 * n, split)?;
        pass &= refusal(
            ("Stand", "rows listed where they no longer stand"),
            venue_name,
            n,
            &few,
            &many,
        );
    }
    Ok(pass)
}

/// docs/spec/queries/pagination.yaml, Position and Reloaded; docs/spec/sync/pages.yaml, Stand
pub(super) fn positions(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    const VENUES: [(bool, &str); 2] = [
        (
            false,
            "the second page's rows deleted by the deployment, online",
        ),
        (
            true,
            "the second page's rows deleted by the deployment while closed, reopened offline, then online",
        ),
    ];
    let mut pass = true;
    for (reload, venue) in VENUES {
        let name = if reload { "reload" } else { "online" };
        pass &= refusal(
            ("Position", "deleted rows listed"),
            venue,
            n,
            &emptied(pack, &dir.join(format!("emptied-{name}-n")), n, reload)?,
            &emptied(
                pack,
                &dir.join(format!("emptied-{name}-10n")),
                10 * n,
                reload,
            )?,
        );
    }
    let mut edits = Vec::new();
    for edit in [Edit::First, Edit::Middle, Edit::Last] {
        let name = edit.name();
        let (few, many) = pair((pack, dir, &format!("loads-{name}")), n, edit.answered(), 0)?;
        edits.push((edit, few, many));
    }
    let Some((_, few, many)) = edits.last() else {
        return Err("no list was loaded".to_owned());
    };
    println!(
        "stand {n} and {} rows: {} and {} loadMores took {} and {} watch runs, at most {} and {} each",
        10 * n,
        few.pages,
        many.pages,
        few.runs,
        many.runs,
        few.most,
        many.most
    );
    println!(
        "stand {n} and {} rows: runs per loadMore by cause, the new page's open {} and {}, the new page on its copy landing {} and {}, the page before {} and {}, other {} and {}",
        10 * n,
        few.causes[0],
        many.causes[0],
        few.causes[1],
        many.causes[1],
        few.causes[2],
        many.causes[2],
        few.causes[3],
        many.causes[3]
    );
    for (edit, few, many) in &edits {
        pass &= super::super::one(
            "Reached",
            &format!(
                "watch runs of a device edit of the {} row after the loads, a list ending on no withheld row",
                edit.name()
            ),
            "runs",
            u64::from(n),
            few.edit,
            many.edit,
        );
    }
    for (merged, venue) in [
        (
            false,
            "a row's content changed by another device, a query of the row opened before the pinned page's copy of it lands",
        ),
        (
            true,
            "a row's content changed twice by another device, the pinned page's copy of the second landing in the turn of the query's copy of the first",
        ),
    ] {
        let name = if merged { "merged" } else { "edited" };
        pass &= super::super::none(
            "Paged",
            &format!("watches showing a row's content the store no longer holds, {venue}"),
            "watches",
            u64::from(n),
            edited(pack, &dir.join(format!("{name}-n")), n, merged)?,
            edited(pack, &dir.join(format!("{name}-10n")), 10 * n, merged)?,
        );
    }
    pass &= super::super::none(
        "Stand",
        "runs of the page before a loadMore's page, a list ending on no withheld row",
        "runs",
        u64::from(n),
        few.bounded,
        many.bounded,
    );
    Ok(pass)
}

/// docs/spec/queries/watches.yaml, Unreturned
pub(super) fn bumped(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    for edit in [Edit::First, Edit::Middle, Edit::Last] {
        let name = edit.name();
        let (few, many) = pair(
            (pack, dir, &format!("withheld-{name}")),
            n,
            edit.answered(),
            1,
        )?;
        println!(
            "stand {n} and {} rows: after the loads, a device edit of the {name} row took {} and {} watch runs, shown by {} and {} pages, {} and {} of them holding its old content and {} and {} publications of them until its push is answered, a list whose pages end on a withheld row",
            10 * n,
            few.edit,
            many.edit,
            few.showing,
            many.showing,
            few.stale,
            many.stale,
            few.published,
            many.published
        );
        pass &= super::super::none(
            "Unreturned",
            &format!(
                "pages not showing a row this device edited, the {name} row of a list whose pages end on a withheld row, once its push is answered"
            ),
            "pages",
            u64::from(n),
            few.answered,
            many.answered,
        );
        println!(
            "stand {n} and {} rows: between its push answer and the copy of the edit, {} and {} pages show the {name} row's old content",
            10 * n,
            few.between,
            many.between
        );
    }
    let edit = Edit::Middle;
    for (push, ending) in [
        (
            Push::Refused,
            "its push is refused, then another device's copy of the row lands",
        ),
        (
            Push::Offline,
            "the device goes offline while its push is unanswered, then online with the push answered and the copy landed",
        ),
    ] {
        let name = format!(
            "{}-{}",
            edit.name(),
            if push == Push::Refused {
                "refused"
            } else {
                "offline"
            }
        );
        let (few, many) = pair((pack, dir, &format!("withheld-{name}")), n, (edit, push), 1)?;
        if push == Push::Offline {
            println!(
                "stand {n} and {} rows: offline with the edit unanswered, {} and {} of the {} and {} pages showing the row are refused",
                10 * n,
                few.refusing,
                many.refusing,
                few.showing,
                many.showing
            );
        }
        pass &= super::super::none(
            "Unreturned",
            &format!(
                "pages still holding the middle row's old content, a list whose pages end on a withheld row, {ending}"
            ),
            "pages",
            u64::from(n),
            few.answered,
            many.answered,
        );
    }
    Ok(pass)
}

/// docs/spec/sync/pages.yaml, Stand
pub(super) fn shared(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    let (few, many) = (
        lists(pack, &dir.join("lists-n"), n)?,
        lists(pack, &dir.join("lists-10n"), 10 * n)?,
    );
    for ((list, few), many) in ["4", "6"].iter().zip(&few).zip(&many) {
        pass &= refusal(
            ("Stand", "rows listed where they no longer stand"),
            &format!(
                "offline, the {list}-row list of two lists of one query, each page ending on a withheld row held whole, the row both end a page on moved by another device past the shorter list's next end"
            ),
            n,
            few,
            many,
        );
    }
    for (halved, event) in [
        (false, "the 4-row list's page after it closed"),
        (
            true,
            "a half of the 4-row list's page after it, closed before the move, opened",
        ),
    ] {
        let name = if halved { "halved" } else { "retired" };
        pass &= refusal(
            ("Stand", "rows listed where they no longer stand"),
            &format!(
                "offline, the 6-row list of two lists of one query, each page ending on a withheld row held whole, the row both end a page on moved by another device past the shorter list's next end, then {event}"
            ),
            n,
            &siblings(pack, &dir.join(format!("{name}-n")), n, halved)?,
            &siblings(pack, &dir.join(format!("{name}-10n")), 10 * n, halved)?,
        );
    }
    Ok(pass)
}
