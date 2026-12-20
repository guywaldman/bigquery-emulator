#[derive(Clone, Copy)]
pub(crate) enum Direction {
    First,
    Last,
}

#[cfg(not(feature = "collation"))]
pub(crate) fn find(
    _: &str,
    _: &str,
    _: &str,
    _: Direction,
) -> Result<Option<(usize, usize)>, &'static str> {
    Err("ICU collation support is unavailable")
}

#[cfg(not(feature = "collation"))]
pub(crate) fn replace(_: &str, _: &str, _: &str, _: &str) -> Result<String, &'static str> {
    Err("ICU collation support is unavailable")
}

#[cfg(not(feature = "collation"))]
pub(crate) fn instr(_: &str, _: &str, _: &str, _: i64, _: i64) -> Result<i64, &'static str> {
    Err("ICU collation support is unavailable")
}

#[cfg(not(feature = "collation"))]
pub(crate) fn split(_: &str, _: &str, _: &str) -> Result<Vec<String>, &'static str> {
    Err("ICU collation support is unavailable")
}

#[cfg(not(feature = "collation"))]
pub(crate) fn sort_key(_: &str, _: &str) -> Result<Vec<u8>, &'static str> {
    Err("ICU collation support is unavailable")
}

pub(crate) fn like(text: &str, pattern: &str, spec: &str) -> Result<bool, &'static str> {
    if pattern.len() > 1024 * 1024 {
        return Err("Collated LIKE exceeds work limit");
    }
    let empty = sort_key("", spec)?;
    let mut parts = vec![String::new()];
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => parts
                .last_mut()
                .unwrap()
                .push(chars.next().ok_or("Invalid LIKE pattern")?),
            '%' if parts.last().is_some_and(|p| !p.is_empty()) => {
                if parts.len() >= 1024 {
                    return Err("Collated LIKE exceeds work limit");
                }
                parts.push(String::new());
            }
            '%' if parts.len() == 1 => parts.push(String::new()),
            '%' => {}
            '_' => return Err("Collated LIKE underscore is unsupported"),
            _ => parts.last_mut().unwrap().push(c),
        }
    }
    if text.len().saturating_mul(parts.len()) > 16 * 1024 * 1024 {
        return Err("Collated LIKE exceeds work limit");
    }
    if parts.len() == 1 {
        return Ok(sort_key(text, spec)? == sort_key(&parts[0], spec)?);
    }
    let mut remaining = text;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() || sort_key(part, spec)? == empty {
            continue;
        }
        let last_anchored = i + 1 == parts.len();
        let direction = if last_anchored {
            Direction::Last
        } else {
            Direction::First
        };
        let Some((start, end)) = find(remaining, part, spec, direction)? else {
            return Ok(false);
        };
        let byte_offset = |n: usize| -> Option<usize> {
            let mut utf16 = 0;
            for (i, ch) in remaining.char_indices() {
                if utf16 == n {
                    return Some(i);
                }
                utf16 += ch.len_utf16();
            }
            (utf16 == n).then_some(remaining.len())
        };
        let start = byte_offset(start).ok_or("Invalid collation match boundary")?;
        let end = byte_offset(end).ok_or("Invalid collation match boundary")?;
        if i == 0 && sort_key(&remaining[..start], spec)? != empty {
            return Ok(false);
        }
        if last_anchored && sort_key(&remaining[end..], spec)? != empty {
            return Ok(false);
        }
        remaining = &remaining[end..];
    }
    Ok(true)
}

#[cfg(feature = "collation")]
mod icu {
    use super::Direction;
    use libloading::Library;
    use std::{
        ffi::{CStr, CString, c_char, c_void},
        sync::OnceLock,
    };

    type Open = unsafe extern "C" fn(*const c_char, *mut i32) -> *mut c_void;
    type Close = unsafe extern "C" fn(*mut c_void);
    type Strength = unsafe extern "C" fn(*mut c_void, i32);
    type SearchOpen = unsafe extern "C" fn(
        *const u16,
        i32,
        *const u16,
        i32,
        *mut c_void,
        *mut c_void,
        *mut i32,
    ) -> *mut c_void;
    type SearchMove = unsafe extern "C" fn(*mut c_void, *mut i32) -> i32;
    type SearchAttribute = unsafe extern "C" fn(*mut c_void, i32, i32, *mut i32);
    type SearchLength = unsafe extern "C" fn(*const c_void) -> i32;
    type SearchCollator = unsafe extern "C" fn(*const c_void) -> *const c_void;
    type SortKey = unsafe extern "C" fn(*const c_void, *const u16, i32, *mut u8, i32) -> i32;
    struct Icu {
        _library: Library,
        open: Open,
        close: Close,
        strength: Strength,
        search_open: SearchOpen,
        search_close: Close,
        first: SearchMove,
        last: SearchMove,
        next: SearchMove,
        previous: SearchMove,
        set_attribute: SearchAttribute,
        length: SearchLength,
        search_collator: SearchCollator,
        sort_key: SortKey,
        locales: Vec<String>,
    }

    fn api() -> Result<&'static Icu, &'static str> {
        static ICU: OnceLock<Option<Icu>> = OnceLock::new();
        ICU.get_or_init(|| {
            #[cfg(target_os = "macos")]
            let paths: Vec<String> = [
                "/opt/homebrew/opt/icu4c/lib/libicui18n.dylib",
                "/usr/local/opt/icu4c/lib/libicui18n.dylib",
                "/usr/lib/libicucore.A.dylib",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect();
            #[cfg(target_os = "linux")]
            let paths: Vec<String> = [
                "/usr/lib/x86_64-linux-gnu",
                "/usr/lib/aarch64-linux-gnu",
                "/usr/lib64",
                "/usr/lib",
            ]
            .into_iter()
            .flat_map(|dir| {
                std::iter::once(format!("{dir}/libicui18n.so")).chain(
                    (50..=99)
                        .rev()
                        .map(move |v| format!("{dir}/libicui18n.so.{v}")),
                )
            })
            .collect();
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            let paths: Vec<String> = Vec::new();
            for path in paths {
                // Only trusted absolute system paths are considered. The library is retained for all function-pointer calls.
                let Ok(library) = (unsafe { Library::new(path) }) else {
                    continue;
                };
                let suffix = std::iter::once(String::new())
                    .chain((50..=99).rev().map(|v| format!("_{v}")))
                    .find(|suffix| unsafe {
                        library
                            .get::<Open>(format!("ucol_open{suffix}").as_bytes())
                            .is_ok()
                    });
                let Some(suffix) = suffix else {
                    continue;
                };
                unsafe fn symbol<T: Copy>(
                    library: &Library,
                    name: &str,
                    suffix: &str,
                ) -> Option<T> {
                    unsafe {
                        library
                            .get::<T>(format!("{name}{suffix}").as_bytes())
                            .ok()
                            .map(|symbol| *symbol)
                    }
                }
                // Each symbol uses ICU's stable C ABI and the same detected major-version suffix.
                let loaded = unsafe {
                    (|| {
                        let count: unsafe extern "C" fn() -> i32 =
                            symbol(&library, "uloc_countAvailable", &suffix)?;
                        let get: unsafe extern "C" fn(i32) -> *const c_char =
                            symbol(&library, "uloc_getAvailable", &suffix)?;
                        let mut locales: Vec<String> = (0..count())
                            .filter_map(|i| {
                                let ptr = get(i);
                                (!ptr.is_null()).then(|| {
                                    CStr::from_ptr(ptr).to_string_lossy().to_ascii_lowercase()
                                })
                            })
                            .collect();
                        locales.sort_unstable();
                        Some(Icu {
                            open: symbol(&library, "ucol_open", &suffix)?,
                            close: symbol(&library, "ucol_close", &suffix)?,
                            strength: symbol(&library, "ucol_setStrength", &suffix)?,
                            search_open: symbol(&library, "usearch_openFromCollator", &suffix)?,
                            search_close: symbol(&library, "usearch_close", &suffix)?,
                            first: symbol(&library, "usearch_first", &suffix)?,
                            last: symbol(&library, "usearch_last", &suffix)?,
                            next: symbol(&library, "usearch_next", &suffix)?,
                            previous: symbol(&library, "usearch_previous", &suffix)?,
                            set_attribute: symbol(&library, "usearch_setAttribute", &suffix)?,
                            length: symbol(&library, "usearch_getMatchedLength", &suffix)?,
                            search_collator: symbol(&library, "usearch_getCollator", &suffix)?,
                            sort_key: symbol(&library, "ucol_getSortKey", &suffix)?,
                            locales,
                            _library: library,
                        })
                    })()
                };
                if loaded.is_some() {
                    return loaded;
                }
            }
            None
        })
        .as_ref()
        .ok_or("ICU collation support is unavailable")
    }

    fn search<T>(
        text: &str,
        pattern: &str,
        spec: &str,
        run: impl FnOnce(&Icu, *mut c_void, &[u16], &mut i32) -> Result<T, &'static str>,
    ) -> Result<T, &'static str> {
        let (locale, insensitive) = spec
            .strip_suffix(":ci")
            .map_or((spec, false), |s| (s, true));
        if locale.is_empty()
            || locale.len() > 64
            || !locale
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        {
            return Err("Unsupported collation");
        }
        let api = api()?;
        let canonical: String = locale
            .chars()
            .map(|c| {
                if c == '-' {
                    '_'
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect();
        if canonical != "und"
            && canonical != "root"
            && api.locales.binary_search(&canonical).is_err()
        {
            return Err("Unsupported collation");
        }
        let locale = CString::new(locale).map_err(|_| "Unsupported collation")?;
        let text: Vec<u16> = text.encode_utf16().collect();
        let pattern: Vec<u16> = pattern.encode_utf16().collect();
        let text_len = i32::try_from(text.len()).map_err(|_| "Collation input too large")?;
        let pattern_len = i32::try_from(pattern.len()).map_err(|_| "Collation input too large")?;
        let mut status = 0;
        // ICU borrows the UTF-16 buffers until both search and collator are closed.
        unsafe {
            let collator = (api.open)(locale.as_ptr(), &mut status);
            if collator.is_null() || status > 0 {
                if !collator.is_null() {
                    (api.close)(collator);
                }
                return Err("Unable to initialize ICU collation");
            }
            if insensitive {
                (api.strength)(collator, 1);
            }
            let search = (api.search_open)(
                pattern.as_ptr(),
                pattern_len,
                text.as_ptr(),
                text_len,
                collator,
                std::ptr::null_mut(),
                &mut status,
            );
            if search.is_null() || status > 0 {
                if !search.is_null() {
                    (api.search_close)(search);
                }
                (api.close)(collator);
                return Err("Unable to initialize ICU search");
            }
            let result = run(api, search, &text, &mut status);
            (api.search_close)(search);
            (api.close)(collator);
            if status > 0 {
                return Err("ICU collation search failed");
            }
            result
        }
    }
    pub(crate) fn find(
        text: &str,
        pattern: &str,
        spec: &str,
        direction: Direction,
    ) -> Result<Option<(usize, usize)>, &'static str> {
        if text.is_empty() || pattern.is_empty() {
            return search("a", "a", spec, |_, _, _, _| Ok(None));
        }
        search(text, pattern, spec, |api, search, _, status| unsafe {
            let position = match direction {
                Direction::First => (api.first)(search, status),
                Direction::Last => (api.last)(search, status),
            };
            let length = if position >= 0 {
                (api.length)(search)
            } else {
                0
            };
            Ok((position >= 0 && length > 0)
                .then_some((position as usize, (position + length) as usize)))
        })
    }
    pub(crate) fn sort_key(text: &str, spec: &str) -> Result<Vec<u8>, &'static str> {
        let text: Vec<u16> = text.encode_utf16().collect();
        let len = i32::try_from(text.len()).map_err(|_| "Collation input too large")?;
        search("a", "a", spec, |api, search, _, _| unsafe {
            let collator = (api.search_collator)(search);
            let required = (api.sort_key)(collator, text.as_ptr(), len, std::ptr::null_mut(), 0);
            if required <= 0 || required > 10 * 1024 * 1024 {
                return Err("Collation key too large");
            }
            let mut result = vec![0; required as usize];
            let written =
                (api.sort_key)(collator, text.as_ptr(), len, result.as_mut_ptr(), required);
            if written != required {
                return Err("ICU collation key failed");
            }
            Ok(result)
        })
    }
    pub(crate) fn instr(
        text: &str,
        pattern: &str,
        spec: &str,
        position: i64,
        occurrence: i64,
    ) -> Result<i64, &'static str> {
        if position == 0 || occurrence <= 0 {
            return Err("Invalid INSTR argument");
        }
        let len = text.chars().count() as i64;
        let start = if position > 0 {
            position - 1
        } else {
            len.saturating_add(position)
                .saturating_add(i64::from(pattern.is_empty()))
        };
        if pattern.is_empty() {
            search("a", "a", spec, |_, _, _, _| Ok(()))?;
            let index = if position > 0 {
                start.checked_add(occurrence - 1)
            } else {
                start.checked_sub(occurrence - 1)
            };
            return Ok(index.filter(|i| *i >= 0 && *i <= len).map_or(0, |i| i + 1));
        }
        if start < 0 || start > len || text.is_empty() {
            search("a", "a", spec, |_, _, _, _| Ok(()))?;
            return Ok(0);
        }
        let target = text
            .chars()
            .take(start as usize)
            .map(char::len_utf16)
            .sum::<usize>();
        search(text, pattern, spec, |api, search, text, status| unsafe {
            // Enable overlapping matches, as INSTR counts each matching start position.
            (api.set_attribute)(search, 0, 1, status);
            let mut found = if position > 0 {
                (api.first)(search, status)
            } else {
                (api.last)(search, status)
            };
            let mut remaining = occurrence;
            while found >= 0 && *status <= 0 {
                if (position > 0 && found as usize >= target)
                    || (position < 0 && found as usize <= target)
                {
                    remaining -= 1;
                    if remaining == 0 {
                        let count =
                            std::char::decode_utf16(text[..found as usize].iter().copied()).count();
                        return Ok(count as i64 + 1);
                    }
                }
                found = if position > 0 {
                    (api.next)(search, status)
                } else {
                    (api.previous)(search, status)
                };
            }
            Ok(0)
        })
    }
    pub(crate) fn split(
        text: &str,
        pattern: &str,
        spec: &str,
    ) -> Result<Vec<String>, &'static str> {
        if text.len() > 10 * 1024 * 1024 {
            return Err("SPLIT input too large");
        }
        if pattern.is_empty() {
            search("a", "a", spec, |_, _, _, _| Ok(()))?;
            if text.is_empty() {
                return Ok(vec![String::new()]);
            }
            let result: Vec<String> = text
                .chars()
                .take(1_000_001)
                .map(|c| c.to_string())
                .collect();
            if result.len() > 1_000_000 {
                return Err("SPLIT result too large");
            }
            return Ok(result);
        }
        if text.is_empty() {
            search("a", "a", spec, |_, _, _, _| Ok(()))?;
            return Ok(vec![String::new()]);
        }
        search(text, pattern, spec, |api, search, text, status| unsafe {
            let mut result = Vec::new();
            let mut previous = 0;
            let mut position = (api.first)(search, status);
            while position >= 0 && *status <= 0 {
                let start = position as usize;
                let end = start + (api.length)(search) as usize;
                if end <= start || start < previous || end > text.len() {
                    return Err("Invalid ICU match");
                }
                if result.len() >= 1_000_000 {
                    return Err("SPLIT result too large");
                }
                result.push(
                    String::from_utf16(&text[previous..start]).map_err(|_| "Invalid ICU match")?,
                );
                previous = end;
                position = (api.next)(search, status);
            }
            result.push(String::from_utf16(&text[previous..]).map_err(|_| "Invalid ICU match")?);
            Ok(result)
        })
    }
    pub(crate) fn replace(
        text: &str,
        pattern: &str,
        replacement: &str,
        spec: &str,
    ) -> Result<String, &'static str> {
        if text.is_empty() || pattern.is_empty() {
            return search("a", "a", spec, |_, _, _, _| Ok(text.to_owned()));
        }
        search(text, pattern, spec, |api, search, text, status| unsafe {
            let replacement: Vec<u16> = replacement.encode_utf16().collect();
            let mut result = Vec::new();
            let mut previous = 0;
            let mut position = (api.first)(search, status);
            while position >= 0 && *status <= 0 {
                let start = position as usize;
                let end = start + (api.length)(search) as usize;
                if end <= start || start < previous || end > text.len() {
                    return Err("Invalid ICU match");
                }
                if result
                    .len()
                    .saturating_add(start - previous)
                    .saturating_add(replacement.len())
                    > 10 * 1024 * 1024
                {
                    return Err("REPLACE result too large");
                }
                result.extend_from_slice(&text[previous..start]);
                result.extend_from_slice(&replacement);
                previous = end;
                position = (api.next)(search, status);
            }
            if result.len().saturating_add(text.len() - previous) > 10 * 1024 * 1024 {
                return Err("REPLACE result too large");
            }
            result.extend_from_slice(&text[previous..]);
            let result = String::from_utf16(&result).map_err(|_| "Invalid ICU match")?;
            if result.len() > 10 * 1024 * 1024 {
                return Err("REPLACE result too large");
            }
            Ok(result)
        })
    }
}
#[cfg(feature = "collation")]
pub(crate) use icu::{find, instr, replace, sort_key, split};

#[cfg(test)]
mod tests {
    use super::{Direction, find};

    #[cfg(feature = "collation")]
    use serde_json::json;

    #[test]
    #[cfg(feature = "collation")]
    fn collation_affixes_use_icu_search() {
        if matches!(
            find("a", "a", "und:ci", Direction::First),
            Err("ICU collation support is unavailable")
        ) {
            return;
        }
        let engine = crate::Engine::open(None).unwrap();
        for (sql, expected) in [
            (
                "SELECT STARTS_WITH(COLLATE('AbC', 'und:ci'), 'a') AS v",
                true,
            ),
            (
                "SELECT ENDS_WITH(COLLATE('aБВ', 'und:ci'), 'бв') AS v",
                true,
            ),
            (
                "SELECT STARTS_WITH(COLLATE('AbC', 'und:ci'), '') AS v",
                false,
            ),
            (
                "SELECT STARTS_WITH(COLLATE('AbC', 'binary'), 'a') AS v",
                false,
            ),
            (
                "SELECT STARTS_WITH(COLLATE('chlieb', 'sk'), 'c') AS v",
                false,
            ),
            (
                "SELECT STARTS_WITH(COLLATE('chlieb', 'sk'), 'ch') AS v",
                true,
            ),
        ] {
            let result = match engine.query("p", sql, &json!({})) {
                Ok(result) => result,
                Err(error) => panic!("{sql}: {error:?}"),
            };
            assert_eq!(result.rows[0]["v"], expected, "{sql}");
        }
    }

    #[test]
    fn availability_and_search() {
        let result = find("AbC", "a", "und:ci", Direction::First);
        #[cfg(feature = "collation")]
        assert!(matches!(
            result,
            Ok(Some((0, 1))) | Err("ICU collation support is unavailable")
        ));
        #[cfg(not(feature = "collation"))]
        assert_eq!(result, Err("ICU collation support is unavailable"));
    }

    #[test]
    #[cfg(feature = "collation")]
    fn replacement_uses_collation_matches() {
        if matches!(
            find("a", "a", "und:ci", Direction::First),
            Err("ICU collation support is unavailable")
        ) {
            return;
        }
        let engine = crate::Engine::open(None).unwrap();
        for (sql, expected) in [
            (
                "SELECT REPLACE(COLLATE('chlieb CHLIEB', 'sk:ci'), 'ch', 'X') AS v",
                "Xlieb XLIEB",
            ),
            (
                "SELECT REPLACE(COLLATE('chlieb', 'sk'), 'c', 'X') AS v",
                "chlieb",
            ),
            (
                "SELECT REPLACE(COLLATE('abc', 'binary'), '', 'X') AS v",
                "abc",
            ),
        ] {
            let result = engine.query("p", sql, &json!({})).unwrap();
            assert_eq!(result.rows[0]["v"], expected, "{sql}");
        }
    }
}
