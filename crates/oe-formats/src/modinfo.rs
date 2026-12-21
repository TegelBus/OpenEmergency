//! `e4mod.info`: the small UTF-16 XML file in every installed mod folder.
//!
//! ```xml
//! <e4mod>
//!     <mod name="..." author="..." comment="..." />
//! </e4mod>
//! ```

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModInfo {
    pub name: String,
    pub author: String,
    pub comment: String,
}

/// Decode UTF-16 (with BOM), UTF-8 (with or without BOM) or Latin-1 text.
pub fn decode_text(data: &[u8]) -> String {
    let utf16 = |bytes: &[u8], le: bool| -> String {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| {
                if le {
                    u16::from_le_bytes(c)
                } else {
                    u16::from_be_bytes(c)
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match data {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => match std::str::from_utf8(data) {
            Ok(s) => s.to_owned(),
            Err(_) => data.iter().map(|&b| b as char).collect(),
        },
    }
}

impl ModInfo {
    pub fn parse(data: &[u8]) -> Option<Self> {
        let text = decode_text(data);
        let start = text.find("<mod ")?;
        let tag = &text[start..text[start..].find('>')? + start];
        Some(ModInfo {
            name: attr(tag, "name").unwrap_or_default(),
            author: attr(tag, "author").unwrap_or_default(),
            comment: attr(tag, "comment").unwrap_or_default(),
        })
    }
}

fn attr(tag: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(
        tag[start..end]
            .replace("&quot;", "\"")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_utf16() {
        let xml = "<e4mod>\r\n    <mod name=\"Test Mod 1.0\" author=\"Jesse &amp; co\" comment=\"Hoi\" />\r\n</e4mod>\r\n";
        let mut data = vec![0xFF, 0xFE];
        for u in xml.encode_utf16() {
            data.extend_from_slice(&u.to_le_bytes());
        }
        let info = ModInfo::parse(&data).unwrap();
        assert_eq!(info.name, "Test Mod 1.0");
        assert_eq!(info.author, "Jesse & co");
        assert_eq!(info.comment, "Hoi");
    }
}
