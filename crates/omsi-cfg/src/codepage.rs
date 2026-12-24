//! Which code page a content file was written in, and the other spellings a file name
//! may have picked up on its way to the disk.
//!
//! OMSI is a Delphi program that reads its text files with the system's ANSI code page: a
//! Russian installation reads Windows-1251, a Polish or Czech one Windows-1250, a German
//! one Windows-1252. A mod is written for the code page of its author, so the LiAZ 5292 or
//! the Scania Citywide's Russian cockpit texts only read as Cyrillic on a Russian Windows;
//! read as 1252, the LiAZ called itself "ËèÀÇ 5292.20". openOMSI looks at every file on
//! its own ([`detect`]), except on a Windows whose ANSI code page is a double-byte one
//! (Chinese, Japanese, Korean): there it reads what is not UTF-8 in that code page, as
//! OMSI does, since a hanzi folder name in an `ailists.cfg` reads as nothing else.
//!
//! File names have a second problem: a zip archive stores a name without its UTF-8 flag in
//! the OEM code page of the machine that made it (CP866 on a Russian one), and the tool
//! that unpacked it guessed another (the Scania's `верх.png` arrived as `óąÓň.png`, CP866
//! bytes read as CP852). [`name_variants`] lists the names a file may carry for one that a
//! content file asks for, so the lookup finds it all the same.

use encoding_rs::Encoding;

/// The code pages content is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodePage {
    Utf8,
    Windows1250,
    Windows1251,
    Windows1252,
    /// CP936, simplified Chinese.
    Gbk,
    /// CP950, traditional Chinese.
    Big5,
    /// CP932, Japanese.
    ShiftJis,
    /// CP949, Korean.
    EucKr,
}

impl CodePage {
    pub fn encoding(self) -> &'static Encoding {
        match self {
            CodePage::Utf8 => encoding_rs::UTF_8,
            CodePage::Windows1250 => encoding_rs::WINDOWS_1250,
            CodePage::Windows1251 => encoding_rs::WINDOWS_1251,
            CodePage::Windows1252 => encoding_rs::WINDOWS_1252,
            CodePage::Gbk => encoding_rs::GBK,
            CodePage::Big5 => encoding_rs::BIG5,
            CodePage::ShiftJis => encoding_rs::SHIFT_JIS,
            CodePage::EucKr => encoding_rs::EUC_KR,
        }
    }

    /// The double-byte code page a Windows ANSI code page number stands for.
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    fn double_byte(acp: u32) -> Option<CodePage> {
        match acp {
            936 => Some(CodePage::Gbk),
            950 => Some(CodePage::Big5),
            932 => Some(CodePage::ShiftJis),
            949 => Some(CodePage::EucKr),
            _ => None,
        }
    }
}

/// The system's ANSI code page when it is a double-byte one or Windows-1250 (Windows only).
fn system_code_page() -> Option<CodePage> {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetACP() -> u32;
        }
        static ACP: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        // SAFETY: GetACP takes nothing and only returns a number.
        let acp = *ACP.get_or_init(|| unsafe { GetACP() });
        CodePage::double_byte(acp).or((acp == 1250).then_some(CodePage::Windows1250))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// A byte that is a letter in Windows-1251 (А-я, Ё, ё).
fn cyrillic_letter(b: u8) -> bool {
    b >= 0xC0 || b == 0xA8 || b == 0xB8
}

/// Bytes that are letters in Windows-1250 but signs in 1252: lower case ł ą ś ź (³ ¹ œ Ÿ)
/// and capitals Ł Ą Ś Ź Ż (£ ¥ Œ  ¯).
fn central_european_lower(b: u8) -> bool {
    matches!(b, 0xB3 | 0xB9 | 0x9C | 0x9F)
}

fn central_european_upper(b: u8) -> bool {
    matches!(b, 0xA3 | 0xA5 | 0x8C | 0x8F | 0xAF)
}

/// Bytes that are Czech, Slovak or Polish letters in Windows-1250 but other letters or
/// signs in 1252: lower case ě ř ů ň ť ľ ż (ì ø ù ò \u{9d} ¾ ¿) and capitals Ě Ř Ů Ň Ť Ľ
/// (Ì Ø Ù Ò \u{8d} ¼). Czech is written almost only with these and the letters both code
/// pages share (á í š ž), so "Třebenická" read as 1252 became "Tøebenická".
fn czech_lower(b: u8) -> bool {
    matches!(b, 0xEC | 0xF8 | 0xF9 | 0xF2 | 0x9D | 0xBE | 0xBF)
}

fn czech_upper(b: u8) -> bool {
    matches!(b, 0xCC | 0xD8 | 0xD9 | 0xD2 | 0x8D | 0xBC)
}

/// æ å Æ Å: Danish or Norwegian, whose ø is the same byte as ř.
fn nordic(b: u8) -> bool {
    matches!(b, 0xE6 | 0xE5 | 0xC6 | 0xC5)
}

/// Bytes that are Serbian, Croatian, Bosnian or Slovene letters in Windows-1250 and other
/// letters in 1252: Č č (È è), Ć ć (Æ æ), Đ đ (Ð ð). Š Ž š ž are the same bytes in both,
/// so a stop list with them alone reads right either way.
fn south_slavic(b: u8) -> bool {
    matches!(b, 0xC8 | 0xE8 | 0xC6 | 0xE6 | 0xD0 | 0xF0)
}

/// Š Ž š ž: the same bytes in 1250 and 1252, a sign a text is from these parts at all.
fn s_z_caron(b: u8) -> bool {
    matches!(b, 0x8A | 0x8E | 0x9A | 0x9E)
}

/// Letters a Western text has and a South Slavic one never: every accented letter of
/// Windows-1252 but the three that are č ć đ there (è æ ð) and the shared š ž - à á â ã ä å
/// ç é ê ë ì í î ï ñ ò ó ô õ ö ø ù ú û ü ý ÿ and their capitals. Serbian, Croatian, Bosnian
/// and Slovene write none of them.
fn western_only(b: u8) -> bool {
    matches!(b, 0xC0..=0xC5 | 0xC7 | 0xC9..=0xCF | 0xD1..=0xD6 | 0xD8..=0xDD | 0xE0..=0xE5 | 0xE7 | 0xE9..=0xEF | 0xF1..=0xF6 | 0xF8..=0xFD | 0xFF)
}

/// The code page `bytes` (without a byte-order mark) were most likely written in.
///
/// * valid UTF-8 with anything beyond ASCII in it is UTF-8 (newer mods);
/// * Russian text is words of Cyrillic letters, i.e. runs of three and more bytes of
///   `0xC0..=0xFF`; a Western text never has three accented letters in a row (German has
///   at most two, "Größe"), so half of the high letters sitting in such runs means 1251;
/// * a Polish text has 1250 letters that are signs in 1252 next to plain letters, a Czech
///   or Slovak one 1250 letters inside words that would be rare accented letters there
///   (ø, ì, ù, ò), more of them than a Danish text has of its æ and å;
/// * everything else is Windows-1252, the code page of the stock content - or 1250 on a
///   Windows that reads its text in that, as OMSI does there (a Czech stop name may have
///   only one ě in a file that is otherwise plain).
///
/// On a Windows with a double-byte ANSI code page, what is not UTF-8 and reads in that one
/// without a broken or private-use character is preferred. Shift-JIS also needs evidence
/// of Japanese text so that a Western name does not turn into unrelated kanji.
pub fn detect(bytes: &[u8]) -> CodePage {
    detect_on(bytes, system_code_page())
}

/// Whether `bytes` are text of the double-byte code page `page`: they read in it without a
/// broken character and without a user-defined one (no content writes those; they are the
/// Private Use Area in Unicode), and in Shift-JIS look like Japanese ([`looks_japanese`]).
/// On a Japanese Windows every German file that read without a broken character was taken
/// as Shift-JIS: 485 of Ahlheim 4's map files, and its trip file's "Eichenhöhe" (ö before
/// h, F6 68) became a user-defined character, so its stops matched the depot file's no more
/// (the vaccination shuttle had no route, and its Faremaster announced no stop).
fn reads_as(page: CodePage, bytes: &[u8]) -> bool {
    let Some(text) = page.encoding().decode_without_bom_handling_and_without_replacement(bytes) else {
        return false;
    };
    if text.chars().any(|c| ('\u{E000}'..='\u{F8FF}').contains(&c)) {
        return false;
    }
    page != CodePage::ShiftJis
        || looks_japanese(bytes)
        || (has_kanji_label(bytes, &text) && single_byte_page(bytes, None) == CodePage::Windows1252)
}

/// A whole line of at least two kanji (a stop name) may have only ASCII-range trail
/// bytes. Accept it only if that same line would contain a C1 control in Windows-1252.
/// Keep other single-byte detections and printable Western text unchanged.
fn has_kanji_label(bytes: &[u8], text: &str) -> bool {
    let control = |b: &u8| matches!(*b, 0x81 | 0x8D | 0x8F | 0x90 | 0x9D);
    bytes.iter().any(control)
        && bytes
            .split(|b| matches!(b, b'\r' | b'\n'))
            .zip(text.split(['\r', '\n']))
            .any(|(raw, line)| {
                let label = line.trim();
                raw.iter().any(control)
                    && label.chars().nth(1).is_some()
                    && label.chars().all(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
            })
}

/// Whether Shift-JIS `bytes` are Japanese rather than Windows-1252 text that happens to read
/// in it. Japanese is written mostly with characters of the lead bytes 0x81-0x9F (kana, the
/// common kanji, full-width signs), and many of them have a second byte of 0x80 or more
/// (all hiragana, half the kanji). Western text read as Shift-JIS has its accented letters
/// as leads 0xE0-0xFC ("ä" before a letter: a rare kanji) or single half-width katakana
/// ("ß", "Ä"), and 0x81-0x9F only from punctuation before an ASCII letter ("driver’s":
/// 92 73) - GreatGrundorf2.hof has six such and seven accented ones.
fn looks_japanese(bytes: &[u8]) -> bool {
    let (mut common, mut rare, mut wide_second) = (0usize, 0usize, 0usize);
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            0x81..=0x9F => {
                common += 1;
                if bytes.get(i + 1).is_some_and(|b| *b >= 0x80) {
                    wide_second += 1;
                }
                i += 2;
            }
            // one byte: ASCII, 0x80, 0xA0 and the half-width katakana
            ..=0xDF => i += 1,
            _ => {
                rare += 1;
                i += 2;
            }
        }
    }
    common > rare && wide_second > 0
}

fn detect_on(bytes: &[u8], system: Option<CodePage>) -> CodePage {
    if bytes.is_ascii() {
        return CodePage::Windows1252;
    }
    if std::str::from_utf8(bytes).is_ok() {
        return CodePage::Utf8;
    }
    // what reads as that code page without a broken character is in it; Russian content on
    // a Chinese Windows almost never does (a Cyrillic word of odd length leaves
    // a lead byte before a space), and read as GBK all the same, a Russian HOF's stops lost
    // their names and no longer matched the map's
    if let Some(page) = system.filter(|p| *p != CodePage::Windows1250) {
        if reads_as(page, bytes) {
            return page;
        }
    }
    single_byte_page(bytes, system)
}

fn single_byte_page(bytes: &[u8], system: Option<CodePage>) -> CodePage {
    let (mut letters, mut in_runs, mut run) = (0usize, 0usize, 0usize);
    let close_run = |run: &mut usize, in_runs: &mut usize| {
        if *run >= 3 {
            *in_runs += *run;
        }
        *run = 0;
    };
    for &b in bytes {
        if cyrillic_letter(b) {
            letters += 1;
            run += 1;
        } else {
            close_run(&mut run, &mut in_runs);
        }
    }
    close_run(&mut run, &mut in_runs);
    if in_runs >= 3 && in_runs * 2 >= letters {
        return CodePage::Windows1251;
    }
    // a lower-case one between two letters ("Głowny"), a capital before one ("Łazarz");
    // "m³/s" in the stock constfiles is neither
    let letter = |i: Option<usize>| {
        i.and_then(|i| bytes.get(i))
            .map(|b| b.is_ascii_alphabetic() || *b >= 0xC0)
            .unwrap_or(false)
    };
    let central = bytes
        .iter()
        .enumerate()
        .filter(|(i, b)| {
            let (before, after) = (letter(i.checked_sub(1)), letter(Some(i + 1)));
            (central_european_lower(**b) && before && after)
                || (central_european_upper(**b) && after)
        })
        .count();
    if central >= 2 {
        return CodePage::Windows1250;
    }
    // "Třebenická", "Štětí"; Italian puts ì ò ù at the end of a word ("più"), where they
    // do not count
    let czech = bytes
        .iter()
        .enumerate()
        .filter(|(i, b)| {
            let (before, after) = (letter(i.checked_sub(1)), letter(Some(i + 1)));
            (czech_lower(**b) && before && after) || (czech_upper(**b) && after)
        })
        .count();
    if czech >= 2 && czech > bytes.iter().filter(|b| nordic(**b)).count() {
        return CodePage::Windows1250;
    }
    // "BEČEJ", "Sremčica", "Ćuprija": a Serbian or Croatian letter inside a word, beside
    // a Š or Ž in the same file (a stop list from these parts always has one; French and
    // Danish never do), and no letter only a Western text has ("Næstved", "Première")
    let south = bytes
        .iter()
        .enumerate()
        .filter(|(i, b)| {
            south_slavic(**b) && letter(Some(i + 1)) && (**b < 0xE0 || letter(i.checked_sub(1)))
        })
        .count();
    if south >= 1 && bytes.iter().any(|b| s_z_caron(*b)) && !bytes.iter().any(|b| western_only(*b))
    {
        return CodePage::Windows1250;
    }
    if system == Some(CodePage::Windows1250) {
        return CodePage::Windows1250;
    }
    CodePage::Windows1252
}

/// `bytes` decoded in the code page [`detect`] finds.
pub fn decode(bytes: &[u8]) -> String {
    if bytes.is_ascii() {
        // ASCII is ASCII in every code page (and the common case by far)
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let (s, _) = detect(bytes).encoding().decode_without_bom_handling(bytes);
    s.into_owned()
}

/// Code page 437, which zip tools use for names without the UTF-8 flag.
pub(crate) const CP437_HIGH: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ', 'Æ',
    'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú', 'ñ', 'Ñ',
    'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕',
    '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦',
    '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐',
    '▀', 'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', '≡', '±',
    '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{a0}',
];

/// Code page 852 (DOS Central European), which unpackers guess for such names too.
const CP852_HIGH: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'ů', 'ć', 'ç', 'ł', 'ë', 'Ő', 'ő', 'î', 'Ź', 'Ä', 'Ć', 'É', 'Ĺ', 'ĺ',
    'ô', 'ö', 'Ľ', 'ľ', 'Ś', 'ś', 'Ö', 'Ü', 'Ť', 'ť', 'Ł', '×', 'č', 'á', 'í', 'ó', 'ú', 'Ą', 'ą',
    'Ž', 'ž', 'Ę', 'ę', '¬', 'ź', 'Č', 'ş', '«', '»', '░', '▒', '▓', '│', '┤', 'Á', 'Â', 'Ě', 'Ş',
    '╣', '║', '╗', '╝', 'Ż', 'ż', '┐', '└', '┴', '┬', '├', '─', '┼', 'Ă', 'ă', '╚', '╔', '╩', '╦',
    '╠', '═', '╬', '¤', 'đ', 'Đ', 'Ď', 'Ë', 'ď', 'Ň', 'Í', 'Î', 'ě', '┘', '┌', '█', '▄', 'Ţ', 'Ů',
    '▀', 'Ó', 'ß', 'Ô', 'Ń', 'ń', 'ň', 'Š', 'š', 'Ŕ', 'Ú', 'ŕ', 'Ű', 'ý', 'Ý', 'ţ', '´', '\u{ad}',
    '˝', '˛', 'ˇ', '˘', '§', '÷', '¸', '°', '¨', '˙', 'ű', 'Ř', 'ř', '■', '\u{a0}',
];

/// A single-byte code page, as a way to turn a name back into the bytes it was made of
/// and to read bytes again.
#[derive(Clone, Copy)]
enum Single {
    Table(&'static [char; 128]),
    Enc(&'static Encoding),
}

impl Single {
    fn encode(self, s: &str) -> Option<Vec<u8>> {
        match self {
            Single::Table(t) => s
                .chars()
                .map(|c| {
                    if c.is_ascii() {
                        Some(c as u8)
                    } else {
                        t.iter().position(|x| *x == c).map(|i| 0x80 + i as u8)
                    }
                })
                .collect(),
            Single::Enc(e) => {
                let (b, _, unmappable) = e.encode(s);
                (!unmappable).then(|| b.into_owned())
            }
        }
    }

    fn decode(self, b: &[u8]) -> String {
        match self {
            Single::Table(t) => b
                .iter()
                .map(|&x| {
                    if x < 0x80 {
                        x as char
                    } else {
                        t[(x - 0x80) as usize]
                    }
                })
                .collect(),
            Single::Enc(e) => e.decode_without_bom_handling(b).0.into_owned(),
        }
    }
}

/// The spellings a file name may have picked up between its author's machine and this
/// one: `name` turned back into bytes in a code page it may have been read in wrongly
/// (the zip OEM pages 437 and 852, Windows 1252 and 1250) and read again in the one it
/// may have been written in (CP866, the Russian OEM page zip tools use, Windows 1251, 1250,
/// 1252, the Turkish 1254, and the double-byte pages of a Korean, Chinese or Japanese system, where Omsi.exe
/// reads an .o3d's texture names in that page). ASCII names have no other spelling; `name`
/// itself is not in the list.
pub fn name_variants(name: &str) -> Vec<String> {
    if name.is_ascii() {
        return Vec::new();
    }
    let read_as = [
        Single::Table(&CP437_HIGH),
        Single::Table(&CP852_HIGH),
        Single::Enc(encoding_rs::WINDOWS_1252),
        Single::Enc(encoding_rs::WINDOWS_1250),
        Single::Enc(encoding_rs::WINDOWS_1251),
    ];
    let written_in = [
        Single::Enc(encoding_rs::IBM866),
        Single::Enc(encoding_rs::WINDOWS_1251),
        Single::Enc(encoding_rs::WINDOWS_1250),
        Single::Enc(encoding_rs::WINDOWS_1252),
        Single::Enc(encoding_rs::WINDOWS_1254),
        Single::Table(&CP437_HIGH),
        Single::Enc(encoding_rs::EUC_KR),
        Single::Enc(encoding_rs::GBK),
        Single::Enc(encoding_rs::BIG5),
        Single::Enc(encoding_rs::SHIFT_JIS),
    ];
    let mut out: Vec<String> = Vec::new();
    for wrong in read_as {
        let Some(bytes) = wrong.encode(name) else {
            continue;
        };
        for right in written_in {
            let v = right.decode(&bytes);
            // bytes that are no text in a double-byte page are no name written in it
            if v != name && !v.contains('\u{fffd}') && !out.contains(&v) {
                out.push(v);
            }
        }
    }
    out
}

/// The same character in the other code pages content is written in: a font made on a
/// Russian machine lists `Л` as the byte 0xCB, which reads as `Ë` in 1252, and a text read
/// in the other code page must still find its letters in it.
pub fn char_variants(c: char) -> Vec<char> {
    if c.is_ascii() {
        return Vec::new();
    }
    let pages = [
        encoding_rs::WINDOWS_1251,
        encoding_rs::WINDOWS_1252,
        encoding_rs::WINDOWS_1250,
    ];
    let mut buf = [0u8; 4];
    let s: &str = c.encode_utf8(&mut buf);
    let mut out = Vec::new();
    for from in pages {
        let (b, _, bad) = from.encode(s);
        if bad || b.len() != 1 {
            continue;
        }
        for to in pages {
            if std::ptr::eq(from, to) {
                continue;
            }
            if let Some(v) = to.decode_without_bom_handling(&b).0.chars().next() {
                if v != c && v != '\u{fffd}' && !out.contains(&v) {
                    out.push(v);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cp1251(s: &str) -> Vec<u8> {
        encoding_rs::WINDOWS_1251.encode(s).0.into_owned()
    }

    fn cp1252(s: &str) -> Vec<u8> {
        encoding_rs::WINDOWS_1252.encode(s).0.into_owned()
    }

    /// `.openomsi-root`: UTF-8, or the Windows code page of an installer up to 0.3.63.
    #[test]
    fn a_noted_folder_is_read_in_either_encoding() {
        let (ru, fr) = ("D:\\Игры\\OMSI 2", "D:\\Jeux vidéo\\OMSI 2");
        for (bytes, path) in [
            (ru.as_bytes().to_vec(), ru),
            (cp1251(ru), ru),
            (fr.as_bytes().to_vec(), fr),
            (cp1252(fr), fr),
        ] {
            assert_eq!(crate::decode_text(&bytes), path);
        }
    }

    #[test]
    fn detects_the_code_page() {
        // Test the heuristic independently of this machine's ANSI code page.
        // System overrides are exercised explicitly in the tests below.
        let detect = |bytes: &[u8]| detect_on(bytes, None);
        assert_eq!(
            detect(&cp1251(
                "[friendlyname]\r\nЛиАЗ\r\n5292.20\r\nЗаводская\r\n"
            )),
            CodePage::Windows1251
        );
        assert_eq!(detect(&cp1251("верх.png")), CodePage::Windows1251);
        // German never has three accented letters in a row, even with "Größe"
        assert_eq!(
            detect(&cp1252("Größe der Straße, Bahnübergang, Müllerstraße")),
            CodePage::Windows1252
        );
        assert_eq!(
            detect(&cp1252("'(c) Rüdiger Hülsmann\r\n{trigger:a}\r\n")),
            CodePage::Windows1252
        );
        let pl = encoding_rs::WINDOWS_1250
            .encode("Łazarz, Śródka, Żegrze, Dworzec Główny")
            .0
            .into_owned();
        assert_eq!(detect(&pl), CodePage::Windows1250);
        assert_eq!(
            detect(&cp1252("Volumenstrom in m³/s, Dichte in g/m³")),
            CodePage::Windows1252
        );
        assert_eq!(detect("Überlandbus".as_bytes()), CodePage::Utf8);
        assert_eq!(decode(&cp1251("ЛиАЗ")), "ЛиАЗ");
    }

    #[test]
    fn a_turkish_file_name_read_as_1252_is_found() {
        assert!(name_variants("ÝÞIKLAR_ðüneþ.bmp").contains(&"İŞIKLAR_ğüneş.bmp".to_string()));
        let dir = std::env::temp_dir().join(format!("openomsi_cp1254_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("İŞIKLAR_ğüneş.bmp"), b"x").unwrap();
        let found = crate::resolve_path(&dir, "ÝÞIKLAR_ðüneþ.bmp");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(found.ends_with("İŞIKLAR_ğüneş.bmp"), "{}", found.display());
    }

    #[test]
    fn detects_czech_and_slovak() {
        let cp1250 = |s: &str| encoding_rs::WINDOWS_1250.encode(s).0.into_owned();
        // stop names of a Czech HOF: only ř, ě, ů tell it from 1252
        let cz = cp1250(
            "Praha,Třebenická\r\nPředboj,rozcestí\r\nKojetice,Tůmovka\r\nObříství,Štěpánský most\r\n",
        );
        assert_eq!(detect_on(&cz, None), CodePage::Windows1250);
        assert_eq!(
            decode(&cz),
            "Praha,Třebenická\r\nPředboj,rozcestí\r\nKojetice,Tůmovka\r\nObříství,Štěpánský most\r\n"
        );
        assert_eq!(
            detect_on(&cp1250("ŘEDITELSTVÍ, Ústí nad Labem, Děčín"), None),
            CodePage::Windows1250
        );
        assert_eq!(
            detect_on(&cp1250("Bratislava, Ľudovít, Kúpeľná"), None),
            CodePage::Windows1250
        );
        // Western text with these letters stays 1252: Italian at the end of a word, Danish
        // with its æ and å, French è (č is left out)
        assert_eq!(
            detect_on(&cp1252("Città più bella, così però"), None),
            CodePage::Windows1252
        );
        assert_eq!(
            detect_on(&cp1252("Københavns Hovedbanegård, Nørreport, Ærø"), None),
            CodePage::Windows1252
        );
        assert_eq!(
            detect_on(&cp1252("Première pièce, très"), None),
            CodePage::Windows1252
        );
        // a single ě does not make a file 1250, unless the system reads 1250 anyway
        let one = cp1250("Libiš\r\nLiběchov\r\n");
        assert_eq!(detect_on(&one, None), CodePage::Windows1252);
        assert_eq!(
            detect_on(&one, Some(CodePage::Windows1250)),
            CodePage::Windows1250
        );
        // and a Czech Windows still finds Russian and UTF-8 text
        assert_eq!(
            detect_on(&cp1251("Улица Ленина"), Some(CodePage::Windows1250)),
            CodePage::Windows1251
        );
        assert_eq!(
            detect_on("Liběchov".as_bytes(), Some(CodePage::Windows1250)),
            CodePage::Utf8
        );
    }

    #[test]
    fn detects_serbian_and_croatian() {
        let cp1250 = |s: &str| encoding_rs::WINDOWS_1250.encode(s).0.into_owned();
        assert_eq!(
            detect_on(&cp1250("BEČEJ, ŽABALJ, NOVI SAD"), None),
            CodePage::Windows1250
        );
        assert_eq!(
            detect_on(&cp1250("Sremčica, Ćuprija, Đurđevo, Šabac"), None),
            CodePage::Windows1250
        );
        // without a Š or Ž beside them the letters read the same as French è and Danish æ
        assert_eq!(
            detect_on(&cp1250("Sremčica, Ćuprija"), None),
            CodePage::Windows1252
        );
        assert_eq!(
            detect_on(&cp1250("ČUKARICKA PADINA, ZA GARAŽU"), None),
            CodePage::Windows1250
        );
        assert_eq!(
            detect_on(&cp1250("Avijatičarsko naselje, Žel. stanica"), None),
            CodePage::Windows1250
        );
        // Western text keeps its page
        assert_eq!(
            detect_on(&cp1252("Genève, Lausanne"), None),
            CodePage::Windows1252
        );
        assert_eq!(
            detect_on(&cp1252("Grève à Genève, Neuchâtel"), None),
            CodePage::Windows1252
        );
        assert_eq!(
            detect_on(&cp1252("Næstved, Køge, Ålborg"), None),
            CodePage::Windows1252
        );
        assert_eq!(
            detect_on(&cp1252("Größe, Straße, Köln"), None),
            CodePage::Windows1252
        );
    }

    #[test]
    fn reads_the_double_byte_system_code_page() {
        let gbk = encoding_rs::GBK
            .encode("Vehicles\\公交车\\x.bus")
            .0
            .into_owned();
        let page = detect_on(&gbk, CodePage::double_byte(936));
        assert_eq!(page, CodePage::Gbk);
        assert_eq!(
            page.encoding().decode_without_bom_handling(&gbk).0,
            "Vehicles\\公交车\\x.bus"
        );
        // UTF-8 stays UTF-8, and other systems keep the guess
        assert_eq!(
            detect_on("公交车".as_bytes(), CodePage::double_byte(936)),
            CodePage::Utf8
        );
        assert_ne!(detect_on(&gbk, CodePage::double_byte(1251)), CodePage::Gbk);
        // a Russian file on a Chinese system is not GBK
        let ru = cp1251("[station]\r\nУлица Ленина\r\nМетро Сокол\r\n");
        assert_eq!(
            detect_on(&ru, CodePage::double_byte(936)),
            CodePage::Windows1251
        );
    }

    /// A short German file on a Japanese Windows reads as Shift-JIS without a broken
    /// character: Ahlheim's trip file "Eichenhöhe Bf Stg. 1A" (ö before h, a user-defined
    /// character) no longer matched the depot file's stop, read as 1252.
    #[test]
    fn a_western_file_on_a_japanese_system_is_not_shift_jis() {
        let sjis = CodePage::double_byte(932);
        let ttp = cp1252("[trip]\r\n901_EBF_UBE\r\nImpfzentr.Essigf.\r\nE\r\n\r\n[station]\r\n5699262\r\n0\r\nEichenhöhe Bf Stg. 1A\r\n");
        assert_eq!(detect_on(&ttp, sjis), CodePage::Windows1252);
        assert!(detect_on(&ttp, sjis).encoding().decode_without_bom_handling(&ttp).0.contains("Eichenhöhe Bf Stg. 1A"));
        // ä before a letter reads as a rare kanji, ß and Ä as half-width katakana
        // and punctuation before a letter as a common kanji (GreatGrundorf2.hof, MAN_D91_ENG.dsc)
        for s in ["Bäckerei", "Straße", "Ärztehaus", "Café Müller", "the driver’s seat", "Einsätze, Einträge – „Größe“, Enthält’s"] {
            assert_eq!(detect_on(&cp1252(s), sjis), CodePage::Windows1252, "{s}");
        }
        assert_eq!(detect_on(&cp1251("ЛиАЗ"), sjis), CodePage::Windows1251);
        // Japanese stays Japanese: kana, common kanji, kanji alone
        for s in ["Vehicles\\路線バス\\x.bus", "東京駅", "ばす停", "ｶﾀｶﾅと駅", "[friendlyname]\r\nいすゞ エルガミオ\r\n", "営業所\r\n系統\r\n", "熊谷駅 籠原", "新宿駅西口"] {
            let b = encoding_rs::SHIFT_JIS.encode(s).0.into_owned();
            assert_eq!(detect_on(&b, sjis), CodePage::ShiftJis, "{s}");
        }
        // and a Chinese system still reads GBK
        let gbk = encoding_rs::GBK.encode("公交车站").0.into_owned();
        assert_eq!(detect_on(&gbk, CodePage::double_byte(936)), CodePage::Gbk);
    }

    #[test]
    fn short_station_names_with_a_control_in_1252_keep_their_kanji_on_932() {
        let sjis = CodePage::double_byte(932);
        // Each trailing byte is below 0x80. As 1252 the leading 0x90 and 0x8f are controls.
        for name in ["新宿駅", "渋谷"] {
            for eol in ["\r\n", "\n", "\r"] {
                let text = format!("[station]{eol}12345{eol}0{eol}{name}{eol}");
                let (bytes, _, failed) = encoding_rs::SHIFT_JIS.encode(&text);
                assert!(!failed);
                let page = detect_on(&bytes, sjis);
                assert_eq!(page, CodePage::ShiftJis, "{name}");
                assert_eq!(page.encoding().decode_without_bom_handling(&bytes).0, text);
                assert_eq!(detect_on(&bytes, None), CodePage::Windows1252);
            }
        }
        for name in ["Eichenhöhe", "the driver’s seat", "ƒoƒX", "‰H“c", "ÊÞ½"] {
            assert_eq!(detect_on(&cp1252(name), sjis), CodePage::Windows1252, "{name}");
        }
        // 0x8f spells a capital Ź on 1250. A valid 1250 detection takes precedence.
        let polish = encoding_rs::WINDOWS_1250.encode("ŹaŹb").0;
        assert_eq!(detect_on(&polish, sjis), CodePage::Windows1250);
        // An existing Cyrillic detection also wins over a possible two-kanji line.
        let cyrillic = b"\x8fa\x92J\r\n\xc0\xc1\xc2\xc3";
        assert_eq!(detect_on(cyrillic, sjis), CodePage::Windows1251);
        // A lone control on another line must not be evidence for an ambiguous label.
        assert_eq!(detect_on(b"\x90V\r\n\x89H\x93c", sjis), CodePage::Windows1252);
        // Ambiguous legacy labels can be supplied as UTF-8 without a system override.
        for name in ["羽田", "バス", "ﾊﾞｽ"] {
            assert_eq!(detect_on(name.as_bytes(), sjis), CodePage::Utf8);
        }
    }

    #[test]
    fn finds_misread_file_names() {
        // CP866 bytes read as CP852 by the unpacker
        assert!(name_variants("óąÓň.png").contains(&"верх.png".to_string()));
        // the same read as CP437 inside a zip
        let cp437: String = encoding_rs::IBM866
            .encode("верх")
            .0
            .iter()
            .map(|&b| CP437_HIGH[(b - 0x80) as usize])
            .collect();
        assert!(name_variants(&cp437).contains(&"верх".to_string()));
        // a 1251 name that was read as 1252
        assert!(name_variants("âåðõ.png").contains(&"верх.png".to_string()));
        assert!(name_variants("plain.png").is_empty());
        // a CP949 (Korean) name in an .o3d, read as 1252 (#990)
        let kr = encoding_rs::EUC_KR.encode("중앙분리봉.bmp").0.into_owned();
        let misread = encoding_rs::WINDOWS_1252
            .decode_without_bom_handling(&kr)
            .0
            .into_owned();
        assert_eq!(misread, "Áß¾ÓºÐ¸®ºÀ.bmp");
        assert!(name_variants(&misread).contains(&"중앙분리봉.bmp".to_string()));
    }

    #[test]
    fn maps_letters_between_code_pages() {
        assert!(char_variants('Л').contains(&'Ë'));
        assert!(char_variants('Ë').contains(&'Л'));
        assert!(char_variants('A').is_empty());
    }
}
