//! docs/spec/fields/feeds.yaml, Carried: what `walker block <dir>` packed unpacks with `lz4_flex`,
//! as a device unpacks it, within LZ4's bound and end-of-block margins.
use std::path::Path;

const ZEROS: &str = "zeros 1048576";

pub(super) fn run(dir: &Path) -> Result<Vec<String>, String> {
    let cases = std::fs::read(dir.join("block.cases")).map_err(|error| error.to_string())?;
    let mut reader = value::Reader::new(&cases);
    let cases = reader
        .list(&mut |reader| Ok((reader.str()?, reader.slice()?, reader.slice()?)))
        .map_err(|_| "block.cases does not read".to_owned())?;
    let mut lines = Vec::new();
    let mut held = 0u64;
    let mut packed = std::collections::BTreeMap::new();
    for (label, raw, block) in &cases {
        let bound = raw.len() + raw.len() / 255 + 16;
        let unpacked = lz4_flex::block::decompress(block, raw.len());
        let why = match &unpacked {
            Err(error) => Some(format!("does not unpack: {error}")),
            Ok(unpacked) if unpacked != raw => Some("unpacks to other bytes".to_owned()),
            Ok(_) if block.len() > bound => {
                Some(format!("{} bytes past the bound {bound}", block.len()))
            }
            Ok(_) if margins(block, raw.len()).is_some() => margins(block, raw.len()),
            Ok(_) if label == ZEROS && block.len() * 100 > raw.len() => {
                Some(format!("packed to {} bytes", block.len()))
            }
            Ok(_) => None,
        };
        match why {
            Some(why) => lines.push(format!("block: {label}: {why}")),
            None => held += 1,
        }
        packed.insert(label.as_str(), (raw.len(), block.len()));
    }
    let all = count(cases.len());
    lines.push(super::gate(
        "Carried",
        "block: inputs Block.encode packs that lz4_flex unpacks to them",
        "inputs",
        (all, all),
        (held, all),
        "all",
        held == all,
    ));
    let (small, large) = (packed.get("snapshots 64"), packed.get("snapshots 640"));
    let ((raw, small), (raw_m, large)) = small.zip(large).ok_or("no snapshots were packed")?;
    lines.push(super::gate(
        "Carried",
        "block: packed bytes of 64 and 640 snapshots",
        "bytes",
        (count(*raw), count(*raw_m)),
        (*small, *large),
        "<= 10x",
        *large <= 10 * *small,
    ));
    Ok(lines)
}

/// Where `block` breaks LZ4's end of block (`lz4_Block_format.md`), unchecked by `lz4_flex`.
fn margins(block: &[u8], size: usize) -> Option<String> {
    let length = |at: &mut usize, nibble: u8| {
        let mut length = usize::from(nibble);
        if nibble == 15 {
            while let Some(&byte) = block.get(*at) {
                *at += 1;
                length += usize::from(byte);
                if byte != 255 {
                    break;
                }
            }
        }
        length
    };
    let (mut at, mut written) = (0, 0);
    while let Some(&token) = block.get(at) {
        at += 1;
        let literals = length(&mut at, token >> 4);
        at += literals;
        written += literals;
        if at >= block.len() {
            return None;
        }
        at += 2;
        let matched = length(&mut at, token & 15) + 4;
        if written + 12 > size {
            return Some(format!(
                "a match starts {} bytes from the end",
                size - written
            ));
        }
        written += matched;
        if written + 5 > size {
            return Some(format!(
                "a match ends {} bytes from the end",
                size - written.min(size)
            ));
        }
    }
    None
}

fn count(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}
