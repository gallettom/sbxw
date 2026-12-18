//! Volume names as `sbx volume ls -q` prints them (sbx 0.56): one per line.
//! The names are sbx's text, never sbxw's: cleaned and bounded before a
//! screen shows them, and checked before one is handed back to sbx as an
//! argument. The table and JSON forms of `sbx volume ls` were never seen and
//! are not read.

/// The longest volume name kept or accepted, in characters.
pub const NAME_LIMIT: usize = 128;
/// The most names kept for one sandbox.
pub const LIST_LIMIT: usize = 200;
/// The most names one removal takes.
pub const RM_LIMIT: usize = 50;

/// The names in the output of `sbx volume ls -q`: one per line, without
/// control or invisible characters, cut at [`NAME_LIMIT`] characters, no
/// duplicate, [`LIST_LIMIT`] at most. A line with whitespace inside it is a
/// sentence, not a name, and one that starts with `-` could never be given
/// back to sbx: both are dropped.
pub fn parse_names(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('-') || line.contains(char::is_whitespace) {
            continue;
        }
        let name: String = line.chars().filter(|c| !c.is_control() && !crate::invisible::is_invisible(*c)).take(NAME_LIMIT).collect();
        if name.is_empty() || name.starts_with('-') || out.contains(&name) {
            continue;
        }
        out.push(name);
        if out.len() == LIST_LIMIT {
            break;
        }
    }
    out
}

/// Is `name` on a line of `raw` exactly as it is, before any cleaning? A
/// removal names only such a volume: one whose shown name differs from what
/// sbx printed would be another argument than the volume's own.
pub fn listed_exactly(raw: &str, name: &str) -> bool {
    raw.lines().any(|l| l.trim() == name)
}

/// A name a removal may pass to sbx as one argument: not empty, not a flag,
/// no whitespace, control or invisible character, [`NAME_LIMIT`] at most.
pub fn check_name(name: &str) -> Result<(), String> {
    let bad = name.is_empty()
        || name.starts_with('-')
        || name.chars().count() > NAME_LIMIT
        || name.chars().any(|c| c.is_whitespace() || c.is_control() || crate::invisible::is_invisible(c));
    match bad {
        true => Err(format!("'{}' is not a volume name", name.chars().filter(|c| !c.is_control()).take(NAME_LIMIT).collect::<String>())),
        false => Ok(()),
    }
}

/// Why volumes cannot be listed or removed with this sbx, or `None` when
/// they can: `sbx volume` came with 0.56, and an unknown version is not
/// taken for a new one.
pub fn unsupported(sbx: Option<(u32, u32, u32)>) -> Option<String> {
    match sbx {
        Some(v) if v >= (0, 56, 0) => None,
        Some((a, b, c)) => Some(format!("Volumes need sbx 0.56 or newer: this sbx is {a}.{b}.{c}.")),
        None => Some("Volumes need sbx 0.56 or newer: sbxw could not read this sbx's version.".into()),
    }
}

/// The refusal of a removal while the sandbox is still there.
pub fn sandbox_exists(sandbox: &str) -> String {
    format!("Remove {sandbox} first: sbx removes a volume only once its sandbox is gone")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_names_are_sbx_s_text_cleaned_bounded_and_checked_before_they_go_back() {
        // One name per line; a sentence, a flag and a repeat are no names.
        let raw = "sandbox-volume-0123abcd\n  sandbox-volume-4567ef01  \n\nNo volumes found\n--force\nsandbox-volume-0123abcd\nvol\u{1b}[31m\u{202e}x\n";
        assert_eq!(parse_names(raw), ["sandbox-volume-0123abcd", "sandbox-volume-4567ef01", "vol[31mx"]);
        assert!(parse_names("").is_empty() && parse_names("\n \n").is_empty());
        let long = "v".repeat(3 * NAME_LIMIT);
        assert_eq!(parse_names(&long)[0].chars().count(), NAME_LIMIT);
        let many: String = (0..LIST_LIMIT + 20).map(|i| format!("v{i}\n")).collect();
        assert_eq!(parse_names(&many).len(), LIST_LIMIT);

        // A removal names a volume exactly as sbx printed it.
        assert!(listed_exactly(raw, "sandbox-volume-4567ef01"));
        assert!(!listed_exactly(raw, "vol[31mx"), "the shown name is not the volume's own");
        assert!(!listed_exactly(raw, "sandbox-volume"));

        assert!(check_name("sandbox-volume-0123abcd").is_ok());
        for bad in ["", "-f", "--sandbox", "a b", "a\nb", "a\u{202e}b", &"v".repeat(NAME_LIMIT + 1)] {
            assert!(check_name(bad).unwrap_err().ends_with("is not a volume name"), "{bad:?}");
        }

        assert_eq!(unsupported(Some((0, 56, 0))), None);
        assert_eq!(unsupported(Some((0, 57, 0))), None);
        assert_eq!(unsupported(Some((0, 55, 2))).unwrap(), "Volumes need sbx 0.56 or newer: this sbx is 0.55.2.");
        assert_eq!(unsupported(None).unwrap(), "Volumes need sbx 0.56 or newer: sbxw could not read this sbx's version.");
        assert_eq!(sandbox_exists("myapp"), "Remove myapp first: sbx removes a volume only once its sandbox is gone");
    }
}
