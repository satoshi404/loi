//! Build stamps and small hashing helpers.

use super::*;

pub(crate) fn mix_tool(hash: &mut u64, tool: &Tool) {
    mix(hash, tool.program.to_string_lossy().as_bytes());
    mix(hash, &(tool.args.len() as u64).to_le_bytes());
    for arg in &tool.args {
        mix(hash, arg.to_string_lossy().as_bytes());
    }
}

pub(crate) fn mix(hash: &mut u64, bytes: &[u8]) {
    *hash ^= bytes.len() as u64;
    *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

pub(crate) fn build_stamp_path(output: &Path) -> PathBuf {
    let mut path = output.as_os_str().to_os_string();
    path.push(".loi-stamp");
    PathBuf::from(path)
}

pub(crate) fn stamp_matches(path: &Path, fingerprint: &str, retained_c: Option<&Path>) -> bool {
    let Ok(stamp) = fs::read_to_string(path) else {
        return false;
    };
    let mut lines = stamp.lines();
    if lines.next().map(str::trim) != Some(fingerprint) {
        return false;
    }
    let recorded = lines
        .find_map(|line| line.strip_prefix("emit-c="))
        .and_then(decode_stamp_path);
    recorded.as_deref() == retained_c
}

pub(crate) fn stamp_contents(fingerprint: &str, retained_c: Option<&Path>) -> String {
    let mut stamp = format!("{fingerprint}\n");
    if let Some(retained_c) = retained_c {
        stamp.push_str("emit-c=");
        stamp.push_str(&encode_stamp_path(retained_c));
        stamp.push('\n');
    }
    stamp
}

pub(crate) fn stamp_retained_c(path: &Path) -> Option<PathBuf> {
    let stamp = fs::read_to_string(path).ok()?;
    stamp
        .lines()
        .find_map(|line| line.strip_prefix("emit-c="))
        .and_then(decode_stamp_path)
}

/// Percent-encodes the characters that would break the line-oriented stamp
/// Percent-encodes the characters that would break the line-oriented stamp
/// format. Other characters (including non-ASCII UTF-8) are kept verbatim.
pub(crate) fn encode_stamp_path(path: &Path) -> String {
    let mut encoded = String::new();
    for ch in path.to_string_lossy().chars() {
        match ch {
            '%' => encoded.push_str("%25"),
            '\n' => encoded.push_str("%0A"),
            '\r' => encoded.push_str("%0D"),
            _ => encoded.push(ch),
        }
    }
    encoded
}

pub(crate) fn decode_stamp_path(text: &str) -> Option<PathBuf> {
    let mut decoded = String::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            decoded.push(ch);
            continue;
        }
        let hi = chars.next()?;
        let lo = chars.next()?;
        let byte = u8::from_str_radix(&format!("{hi}{lo}"), 16).ok()?;
        decoded.push(match byte {
            b'%' => '%',
            0x0A => '\n',
            0x0D => '\r',
            _ => return None,
        });
    }
    Some(PathBuf::from(decoded))
}

pub(crate) fn mix_path(hash: &mut u64, path: &Path) {
    mix(hash, path.to_string_lossy().as_bytes());
}

pub(crate) fn hash_text(text: &str) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    mix(&mut hash, text.as_bytes());
    format!("{hash:016x}")
}

pub(crate) fn hash_file_bytes(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    mix(&mut hash, &bytes);
    Some(format!("{hash:016x}"))
}
