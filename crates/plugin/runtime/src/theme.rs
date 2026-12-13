//! Terminal color schemes a plugin ships in `assets/`, in the
//! `themes/terminal.json` format, read without any UI.

use serde::Deserialize;

/// Most schemes one plugin file may hold.
pub const SCHEMES_PER_FILE: usize = 32;

/// One scheme's colors as `0xrrggbb`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeScheme {
    pub name: String,
    pub background: u32,
    pub foreground: u32,
    /// The foreground when the file gives no cursor color.
    pub cursor: u32,
    pub ansi: [u32; 16],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schemes: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    background: String,
    foreground: String,
    cursor: Option<String>,
    ansi: Vec<String>,
}

/// `{"schemes": [{"name", "background", "foreground", "cursor", "ansi": [16 colors]}]}`,
/// colors as `#rrggbb`.
pub fn parse_schemes(text: &str) -> Result<Vec<ThemeScheme>, String> {
    let file: File = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if file.schemes.is_empty() {
        return Err("\"schemes\" is empty".into());
    }
    if file.schemes.len() > SCHEMES_PER_FILE {
        return Err(format!("at most {SCHEMES_PER_FILE} schemes per file"));
    }
    file.schemes.into_iter().map(scheme).collect()
}

fn scheme(entry: Entry) -> Result<ThemeScheme, String> {
    let name = entry.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 64 {
        return Err("a scheme needs a name of 1 to 64 characters".into());
    }
    let in_scheme = |err: String| format!("{name}: {err}");
    let ansi = entry
        .ansi
        .iter()
        .map(|c| color(c))
        .collect::<Result<Vec<_>, _>>()
        .map_err(in_scheme)?;
    let ansi: [u32; 16] = ansi
        .try_into()
        .map_err(|_| in_scheme("\"ansi\" needs 16 colors".into()))?;
    let foreground = color(&entry.foreground).map_err(in_scheme)?;
    Ok(ThemeScheme {
        background: color(&entry.background).map_err(in_scheme)?,
        foreground,
        cursor: match entry.cursor {
            Some(c) => color(&c).map_err(in_scheme)?,
            None => foreground,
        },
        ansi,
        name,
    })
}

fn color(text: &str) -> Result<u32, String> {
    let hex = text.trim().strip_prefix('#').unwrap_or(text.trim());
    if hex.len() != 6 {
        return Err(format!("{text:?} is not a #rrggbb color"));
    }
    u32::from_str_radix(hex, 16).map_err(|_| format!("{text:?} is not a #rrggbb color"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, ansi: usize, cursor: Option<&str>) -> String {
        let ansi = vec!["\"#000001\""; ansi].join(",");
        let cursor = cursor.map_or(String::new(), |c| format!(",\"cursor\":\"{c}\""));
        format!(
            "{{\"schemes\":[{{\"name\":\"{name}\",\"background\":\"#102030\",\"foreground\":\"#ffffff\"{cursor},\"ansi\":[{ansi}]}}]}}"
        )
    }

    #[test]
    fn parses_a_scheme() {
        let schemes = parse_schemes(&file("Ocean", 16, Some("#ff0000"))).unwrap();
        assert_eq!(schemes.len(), 1);
        assert_eq!(schemes[0].name, "Ocean");
        assert_eq!(schemes[0].background, 0x102030);
        assert_eq!(schemes[0].cursor, 0xff0000);
        assert_eq!(schemes[0].ansi[15], 1);
    }

    #[test]
    fn cursor_defaults_to_foreground() {
        let schemes = parse_schemes(&file("Ocean", 16, None)).unwrap();
        assert_eq!(schemes[0].cursor, 0xffffff);
    }

    #[test]
    fn rejects_bad_files() {
        let err = parse_schemes(&file("Ocean", 15, None)).unwrap_err();
        assert!(err.contains("Ocean") && err.contains("16"), "{err}");
        assert!(parse_schemes(&file("Ocean", 16, Some("red"))).is_err());
        assert!(parse_schemes(&file(" ", 16, None)).is_err());
        assert!(parse_schemes("{\"schemes\":[]}").is_err());
        assert!(parse_schemes("not json").is_err());
        let one = file("A", 16, None);
        let entry = &one["{\"schemes\":[".len()..one.len() - "]}".len()];
        let many = format!("{{\"schemes\":[{}]}}", vec![entry; 33].join(","));
        assert!(parse_schemes(&many).unwrap_err().contains("32"));
    }
}
