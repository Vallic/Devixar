//! The encodings a file is read and written in. UTF-8 is what a file is
//! unless it says otherwise (a byte order mark) or cannot be UTF-8.

use encoding_rs::{Encoding, REPLACEMENT, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252, X_USER_DEFINED};

/// How a file's text is stored: the encoding, and whether the file starts
/// with a byte order mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileEncoding {
    encoding: &'static Encoding,
    bom: bool,
}

impl Default for FileEncoding {
    fn default() -> Self {
        Self {
            encoding: UTF_8,
            bom: false,
        }
    }
}

/// The encodings offered: what to call them, their name, with a mark or not.
const CHOICES: &[(&str, &str, bool)] = &[
    ("UTF-8", "utf-8", false),
    ("UTF-8 with BOM", "utf-8", true),
    ("UTF-16 LE", "utf-16le", true),
    ("UTF-16 BE", "utf-16be", true),
    ("Western (Windows-1252)", "windows-1252", false),
    ("Western (ISO-8859-15)", "iso-8859-15", false),
    ("Central European (Windows-1250)", "windows-1250", false),
    ("Central European (ISO-8859-2)", "iso-8859-2", false),
    ("Baltic (Windows-1257)", "windows-1257", false),
    ("Cyrillic (Windows-1251)", "windows-1251", false),
    ("Cyrillic (KOI8-R)", "koi8-r", false),
    ("Greek (Windows-1253)", "windows-1253", false),
    ("Turkish (Windows-1254)", "windows-1254", false),
    ("Japanese (Shift JIS)", "shift_jis", false),
    ("Japanese (EUC-JP)", "euc-jp", false),
    ("Chinese (GBK)", "gbk", false),
    ("Chinese (Big5)", "big5", false),
    ("Korean (EUC-KR)", "euc-kr", false),
];

impl FileEncoding {
    /// Every encoding offered, with what the list calls it.
    pub fn choices() -> Vec<(&'static str, FileEncoding)> {
        CHOICES
            .iter()
            .filter_map(|(label, name, bom)| {
                Some((
                    *label,
                    FileEncoding {
                        encoding: Encoding::for_label(name.as_bytes())?,
                        bom: *bom,
                    },
                ))
            })
            .collect()
    }

    /// The short name, for the status bar.
    pub fn name(&self) -> String {
        if self.encoding == UTF_8 {
            if self.bom { "UTF-8 BOM" } else { "UTF-8" }.to_string()
        } else if self.encoding == UTF_16LE {
            "UTF-16 LE".to_string()
        } else if self.encoding == UTF_16BE {
            "UTF-16 BE".to_string()
        } else {
            self.encoding.name().to_string()
        }
    }

    /// This encoding for `bytes` read in it: whether UTF-8 has its mark is
    /// what the bytes say, so that saving does not add or drop one.
    pub fn as_read(self, bytes: &[u8]) -> FileEncoding {
        FileEncoding {
            bom: if self.encoding == UTF_8 {
                bytes.starts_with(&[0xEF, 0xBB, 0xBF])
            } else {
                self.bom
            },
            ..self
        }
    }

    /// UTF-8 with a byte order mark: a way to save, not another way to read.
    pub fn is_marked_utf8(&self) -> bool {
        self.encoding == UTF_8 && self.bom
    }

    /// The bytes a line ends with in this encoding: "\n".
    pub fn newline(&self) -> &'static [u8] {
        if self.encoding == UTF_16LE {
            &[0x0A, 0x00]
        } else if self.encoding == UTF_16BE {
            &[0x00, 0x0A]
        } else {
            b"\n"
        }
    }

    pub fn is_utf8(&self) -> bool {
        self.encoding == UTF_8
    }

    /// Two bytes a character: zero bytes are text in it.
    pub fn is_wide(&self) -> bool {
        self.encoding == UTF_16LE || self.encoding == UTF_16BE
    }

    /// An encoding of before Unicode: nothing in a file says it is in one.
    pub fn is_legacy(&self) -> bool {
        // Not "replacement" (labels such as iso-2022-kr): it reads a whole
        // file as one replacement character.
        self.encoding != UTF_8
            && !self.is_wide()
            && self.encoding != REPLACEMENT
            && self.encoding != X_USER_DEFINED
    }

    /// The encoding the setting `legacy_encoding` names, for bytes that are
    /// not UTF-8: Windows-1252 unless it names another of before Unicode.
    pub fn legacy(label: &str) -> FileEncoding {
        Encoding::for_label(label.trim().as_bytes())
            .map(|encoding| FileEncoding {
                encoding,
                bom: false,
            })
            .filter(FileEncoding::is_legacy)
            .unwrap_or_else(FileEncoding::fallback)
    }

    /// The names `legacy_encoding` can have, with what the settings call them.
    pub fn legacy_choices() -> Vec<(&'static str, &'static str)> {
        CHOICES
            .iter()
            .filter(|(_, name, _)| !name.starts_with("utf-"))
            .map(|(label, name, _)| (*name, *label))
            .collect()
    }

    /// What `bytes` say they are: by their byte order mark, or UTF-8 when
    /// they are valid UTF-8. `None` for anything else.
    pub fn detect(bytes: &[u8]) -> Option<FileEncoding> {
        if let Some((encoding, _)) = Encoding::for_bom(bytes) {
            return Some(FileEncoding {
                encoding,
                bom: true,
            });
        }
        std::str::from_utf8(bytes)
            .is_ok()
            .then(FileEncoding::default)
    }

    /// For bytes that are not UTF-8 and say nothing more: every byte is a
    /// character in it, and writing them back gives the same bytes.
    fn fallback() -> FileEncoding {
        FileEncoding {
            encoding: WINDOWS_1252,
            bom: false,
        }
    }

    /// The text of `bytes`, without its byte order mark, and whether some
    /// bytes were not text in this encoding (they read as "�").
    pub fn decode(&self, bytes: &[u8]) -> (String, bool) {
        let (text, wrong) = self.encoding.decode_with_bom_removal(bytes);
        (text.into_owned(), wrong)
    }

    /// The bytes to write for `text`, or the first character the encoding
    /// has no bytes for.
    pub fn encode(&self, text: &str) -> Result<Vec<u8>, char> {
        if self.encoding == UTF_8 {
            let mut bytes = Vec::with_capacity(text.len() + 3);
            if self.bom {
                bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            }
            bytes.extend_from_slice(text.as_bytes());
            return Ok(bytes);
        }
        if self.encoding == UTF_16LE || self.encoding == UTF_16BE {
            // The mark first; `encoding_rs` reads UTF-16 but does not write it.
            let little = self.encoding == UTF_16LE;
            let mut bytes = Vec::with_capacity(text.len() * 2 + 2);
            for unit in std::iter::once(0xFEFF_u16).chain(text.encode_utf16()) {
                bytes.extend_from_slice(&if little {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
            return Ok(bytes);
        }
        let (bytes, _, unmappable) = self.encoding.encode(text);
        if !unmappable {
            return Ok(bytes.into_owned());
        }
        let missing = text.chars().find(|c| {
            let mut buffer = [0u8; 4];
            self.encoding.encode(c.encode_utf8(&mut buffer)).2
        });
        Err(missing.unwrap_or('\u{FFFD}'))
    }
}

#[cfg(test)]
mod tests {
    use super::FileEncoding;

    fn named(label: &str) -> FileEncoding {
        FileEncoding::choices()
            .into_iter()
            .find(|(name, _)| *name == label)
            .unwrap_or_else(|| panic!("{label} is offered"))
            .1
    }

    #[test]
    fn every_choice_is_an_encoding() {
        assert_eq!(FileEncoding::choices().len(), super::CHOICES.len());
        assert_eq!(FileEncoding::choices()[0].1, FileEncoding::default());
    }

    #[test]
    fn detects_marks_and_utf8() {
        assert_eq!(
            FileEncoding::detect("čaj".as_bytes()),
            Some(FileEncoding::default())
        );
        assert_eq!(FileEncoding::detect(b""), Some(FileEncoding::default()));
        let marked = FileEncoding::detect(&[0xEF, 0xBB, 0xBF, b'a']).unwrap();
        assert_eq!(marked.name(), "UTF-8 BOM");
        assert_eq!(
            marked.decode(&[0xEF, 0xBB, 0xBF, b'a']),
            ("a".to_string(), false)
        );
        let utf16 = FileEncoding::detect(&[0xFF, 0xFE, b'a', 0]).unwrap();
        assert_eq!(utf16.name(), "UTF-16 LE");
        assert_eq!(utf16.decode(&[0xFF, 0xFE, b'a', 0]).0, "a");
        assert_eq!(
            FileEncoding::detect(&[0xFE, 0xFF, 0, b'a']).unwrap().name(),
            "UTF-16 BE"
        );
        // Windows-1250 "č" alone is not UTF-8.
        assert_eq!(FileEncoding::detect(&[0xE8]), None);
        // Read as UTF-8 by choice: the mark is there or not, as in the bytes.
        assert_eq!(marked.as_read(b"a"), FileEncoding::default());
        assert_eq!(
            FileEncoding::default().as_read(&[0xEF, 0xBB, 0xBF, b'a']),
            marked
        );
        assert!(marked.is_marked_utf8() && !utf16.is_marked_utf8());
    }

    #[test]
    fn the_setting_names_an_old_encoding() {
        assert_eq!(FileEncoding::legacy("windows-1250").name(), "windows-1250");
        assert_eq!(FileEncoding::legacy(" ISO-8859-2 ").name(), "ISO-8859-2");
        // UTF-8 and nonsense are not what such bytes can be.
        assert_eq!(FileEncoding::legacy("utf-8"), FileEncoding::fallback());
        assert_eq!(FileEncoding::legacy("utf-16le"), FileEncoding::fallback());
        assert_eq!(FileEncoding::legacy("klingon"), FileEncoding::fallback());
        assert_eq!(
            FileEncoding::legacy("iso-2022-kr"),
            FileEncoding::fallback()
        );
        assert_eq!(
            FileEncoding::legacy("x-user-defined"),
            FileEncoding::fallback()
        );
        assert!(FileEncoding::legacy("").is_legacy());
        for (name, _) in FileEncoding::legacy_choices() {
            assert_eq!(
                FileEncoding::legacy(name)
                    .name()
                    .to_lowercase()
                    .replace('_', "-"),
                name.replace('_', "-"),
                "{name}"
            );
        }
    }

    #[test]
    fn writes_back_what_it_read() {
        // Any bytes survive the fallback, so a wrong guess loses nothing.
        let bytes: Vec<u8> = (1..=255).collect();
        let (text, wrong) = FileEncoding::fallback().decode(&bytes);
        assert!(!wrong);
        assert_eq!(FileEncoding::fallback().encode(&text).unwrap(), bytes);

        let central = named("Central European (Windows-1250)");
        assert_eq!(central.decode(&[0xE8, 0x9E]).0, "čž");
        assert_eq!(central.encode("čž").unwrap(), vec![0xE8, 0x9E]);
        // A character the encoding does not have is named, not replaced.
        assert_eq!(central.encode("a→b"), Err('→'));

        for label in [
            "UTF-8 with BOM",
            "UTF-16 LE",
            "UTF-16 BE",
            "Japanese (Shift JIS)",
        ] {
            let encoding = named(label);
            let bytes = encoding.encode("abc 日本語").unwrap();
            assert_eq!(
                encoding.decode(&bytes),
                ("abc 日本語".to_string(), false),
                "{label}"
            );
        }
        assert_eq!(named("Japanese (Shift JIS)").encode("naïve"), Err('ï'));
        assert_eq!(
            named("UTF-16 LE").encode("a").unwrap(),
            vec![0xFF, 0xFE, b'a', 0]
        );
        assert_eq!(
            named("UTF-8 with BOM").encode("a").unwrap(),
            vec![0xEF, 0xBB, 0xBF, b'a']
        );
    }
}
