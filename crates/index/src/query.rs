//! Everything-style instant query parser and fast byte/wildcard matchers.
//!
//! Supported syntax:
//! - Multi-word AND: `vacation 2026 final`
//! - Quoted phrases: `"my report" pdf`
//! - Wildcards: `*.mp4`, `IMG_????.jpg`, `report*2026*`
//! - Extension filter: `ext:mp4;mkv;mov` (or comma-separated)
//! - Type filters: `folder:` / `dir:`, `file:`
//! - Drive filter: `C:`, `D:\`, `E:`
//! - Path matching: `path:projects`, `\videos\2026`, `c:\users\alice`
//! - Negation: `!tmp`, `!*.bak`, `!folder:`

use crate::store::{FileIndex, char_mask_bit, char_mask_bytes};

/// Compiled filename matcher for one positive or negative term.
#[derive(Debug, Clone)]
pub enum TermMatcher {
    /// Case-insensitive substring (stored pre-lowercased).
    Substring(Box<[u8]>),
    /// Fast path for `prefix*` wildcard.
    Prefix(Box<[u8]>),
    /// Fast path for `*suffix` wildcard (e.g. `*.mp4`).
    Suffix(Box<[u8]>),
    /// General `*` / `?` wildcard pattern (matches full filename).
    Wildcard(Box<[u8]>),
}

impl TermMatcher {
    pub fn from_lower_term(lower: &str) -> Self {
        let bytes = lower.as_bytes();
        let has_star = bytes.contains(&b'*');
        let has_qmark = bytes.contains(&b'?');
        if !has_star && !has_qmark {
            return TermMatcher::Substring(bytes.into());
        }
        if !has_qmark {
            // Check for simple `*suffix` (single leading `*`, no other `*`).
            if bytes.starts_with(b"*") && !bytes[1..].contains(&b'*') {
                return TermMatcher::Suffix(bytes[1..].into());
            }
            // Check for simple `prefix*` (single trailing `*`, no other `*`).
            if bytes.ends_with(b"*") && !bytes[..bytes.len() - 1].contains(&b'*') {
                return TermMatcher::Prefix(bytes[..bytes.len() - 1].into());
            }
            // Check for `*sub*` (leading and trailing `*`, no middle `*`).
            if bytes.len() >= 2
                && bytes.starts_with(b"*")
                && bytes.ends_with(b"*")
                && !bytes[1..bytes.len() - 1].contains(&b'*')
            {
                return TermMatcher::Substring(bytes[1..bytes.len() - 1].into());
            }
        }
        TermMatcher::Wildcard(bytes.into())
    }

    #[inline]
    pub fn matches(&self, lower_text: &[u8]) -> bool {
        match self {
            TermMatcher::Substring(needle) => contains_bytes(lower_text, needle),
            TermMatcher::Prefix(prefix) => lower_text.starts_with(prefix),
            TermMatcher::Suffix(suffix) => lower_text.ends_with(suffix),
            TermMatcher::Wildcard(pat) => wildcard_match(pat, lower_text),
        }
    }

    /// Required 32-bit `char_mask` bits that MUST be present in any matching filename.
    pub fn required_char_mask(&self) -> u32 {
        match self {
            TermMatcher::Substring(b) | TermMatcher::Prefix(b) | TermMatcher::Suffix(b) => {
                char_mask_bytes(b)
            }
            TermMatcher::Wildcard(pat) => {
                let mut mask = 0u32;
                for &b in pat.iter() {
                    if b != b'*' && b != b'?' {
                        mask |= char_mask_bit(b);
                    }
                }
                mask
            }
        }
    }

    /// Minimum byte length of any filename that can match this term.
    pub fn min_match_len(&self) -> usize {
        match self {
            TermMatcher::Substring(b) | TermMatcher::Prefix(b) | TermMatcher::Suffix(b) => b.len(),
            TermMatcher::Wildcard(pat) => pat.iter().filter(|&&b| b != b'*').count(),
        }
    }
}

/// Compiled path matcher (matches against the reconstructed lowercased full path).
#[derive(Debug, Clone)]
pub enum PathMatcher {
    Substring(Box<[u8]>),
    Wildcard(Box<[u8]>),
}

impl PathMatcher {
    pub fn from_lower_path(lower: &str) -> Self {
        let normalized = lower.replace('/', "\\");
        let bytes = normalized.as_bytes();
        if bytes.contains(&b'*') || bytes.contains(&b'?') {
            PathMatcher::Wildcard(bytes.into())
        } else {
            PathMatcher::Substring(bytes.into())
        }
    }

    #[inline]
    pub fn matches(&self, lower_full_path: &[u8]) -> bool {
        match self {
            PathMatcher::Substring(needle) => contains_bytes(lower_full_path, needle),
            PathMatcher::Wildcard(pat) => wildcard_match_substring(pat, lower_full_path),
        }
    }
}

/// One parsed term (filename or path, positive or negated).
#[derive(Debug, Clone)]
pub struct QueryTerm {
    pub negated: bool,
    pub matcher: TermMatcher,
}

#[derive(Debug, Clone)]
pub struct PathTerm {
    pub negated: bool,
    pub matcher: PathMatcher,
}

/// Filter on directory vs regular file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KindFilter {
    Any,
    FoldersOnly,
    FilesOnly,
}

/// Compiled query ready to execute directly over [`FileIndex`] with zero allocations.
#[derive(Debug, Clone)]
pub struct CompiledQuery {
    pub raw: String,
    pub kind: KindFilter,
    /// If `Some(ids)`, entry's `ext_id` MUST be in `ids` (or if empty, query matches nothing).
    pub allowed_exts: Option<Vec<u16>>,
    /// Excluded extension IDs (`!ext:tmp;bak`).
    pub excluded_exts: Vec<u16>,
    /// If `Some(vols)`, entry's `volume_id` MUST be in `vols`.
    pub allowed_volumes: Option<Vec<u16>>,
    /// Excluded volume IDs (`!C:`).
    pub excluded_volumes: Vec<u16>,
    /// Pre-computed OR of all positive filename terms' required `char_mask` bits.
    pub required_mask: u32,
    /// Maximum of positive filename terms' `min_match_len`.
    pub min_name_len: usize,
    /// Positive + negative filename matchers.
    pub name_terms: Vec<QueryTerm>,
    /// Positive + negative full-path matchers.
    pub path_terms: Vec<PathTerm>,
    /// True if contradictory filters guarantee 0 matches (e.g. `folder: file:`).
    pub impossible: bool,
}

impl CompiledQuery {
    /// Parse and compile a user query string against `index` (resolves extension and volume IDs).
    pub fn parse(raw: &str, index: &FileIndex) -> Self {
        let mut q = CompiledQuery {
            raw: raw.to_string(),
            kind: KindFilter::Any,
            allowed_exts: None,
            excluded_exts: Vec::new(),
            allowed_volumes: None,
            excluded_volumes: Vec::new(),
            required_mask: 0,
            min_name_len: 0,
            name_terms: Vec::new(),
            path_terms: Vec::new(),
            impossible: false,
        };

        let tokens = tokenize(raw);
        for tok in tokens {
            let (negated, body) = if let Some(rest) = tok.strip_prefix('!') {
                if rest.is_empty() {
                    continue;
                }
                (true, rest)
            } else {
                (false, tok.as_str())
            };

            let lower = body.to_lowercase();

            // Type filters: folder: / dir: / file:
            if lower == "folder:" || lower == "dir:" {
                let want = if negated {
                    KindFilter::FilesOnly
                } else {
                    KindFilter::FoldersOnly
                };
                q.merge_kind(want);
                continue;
            }
            if lower == "file:" {
                let want = if negated {
                    KindFilter::FoldersOnly
                } else {
                    KindFilter::FilesOnly
                };
                q.merge_kind(want);
                continue;
            }

            // Extension filter: ext:mp4;mkv;mov
            if let Some(ext_list) = lower.strip_prefix("ext:") {
                let mut ids = Vec::new();
                for part in ext_list.split(|c| c == ';' || c == ',') {
                    let ext = part.trim().trim_start_matches('.');
                    if ext.is_empty() {
                        continue;
                    }
                    if let Some(id) = index.exts.lookup(ext) {
                        if !ids.contains(&id) {
                            ids.push(id);
                        }
                    }
                }
                if negated {
                    for id in ids {
                        if !q.excluded_exts.contains(&id) {
                            q.excluded_exts.push(id);
                        }
                    }
                } else {
                    // `ext:` only matches files, never folders.
                    q.merge_kind(KindFilter::FilesOnly);
                    match &mut q.allowed_exts {
                        None => q.allowed_exts = Some(ids),
                        Some(existing) => existing.retain(|id| ids.contains(id)),
                    }
                }
                continue;
            }

            // Explicit path filter: path:<fragment>
            if let Some(path_frag) = lower.strip_prefix("path:") {
                if !path_frag.is_empty() {
                    q.path_terms.push(PathTerm {
                        negated,
                        matcher: PathMatcher::from_lower_path(path_frag),
                    });
                }
                continue;
            }

            // Bare drive letter filter: `C:` or `C:\` or `C:/`
            if let Some(drive) = parse_bare_drive(&lower) {
                let matching_vols: Vec<u16> = index
                    .volumes()
                    .iter()
                    .filter(|v| v.online && v.drive_letter == Some(drive))
                    .map(|v| v.id)
                    .collect();
                if negated {
                    for id in matching_vols {
                        if !q.excluded_volumes.contains(&id) {
                            q.excluded_volumes.push(id);
                        }
                    }
                } else {
                    match &mut q.allowed_volumes {
                        None => q.allowed_volumes = Some(matching_vols),
                        Some(existing) => existing.retain(|id| matching_vols.contains(id)),
                    }
                }
                continue;
            }

            // Any term containing a path separator (`\` or `/`) matches against full path.
            // Also optimize `C:\foo` by filtering the drive volume automatically!
            if lower.contains('\\') || lower.contains('/') {
                if !negated && lower.len() >= 3 && lower.as_bytes()[0].is_ascii_alphabetic()
                    && lower.as_bytes()[1] == b':'
                    && (lower.as_bytes()[2] == b'\\' || lower.as_bytes()[2] == b'/')
                {
                    let drive = lower.as_bytes()[0];
                    let matching_vols: Vec<u16> = index
                        .volumes()
                        .iter()
                        .filter(|v| v.online && v.drive_letter == Some(drive))
                        .map(|v| v.id)
                        .collect();
                    match &mut q.allowed_volumes {
                        None => q.allowed_volumes = Some(matching_vols),
                        Some(existing) => existing.retain(|id| matching_vols.contains(id)),
                    }
                }
                q.path_terms.push(PathTerm {
                    negated,
                    matcher: PathMatcher::from_lower_path(&lower),
                });
                continue;
            }

            // Standard filename term (substring or wildcard).
            let matcher = TermMatcher::from_lower_term(&lower);
            if !negated {
                q.required_mask |= matcher.required_char_mask();
                q.min_name_len = q.min_name_len.max(matcher.min_match_len());
            }
            q.name_terms.push(QueryTerm { negated, matcher });
        }

        if let Some(exts) = &q.allowed_exts {
            if exts.is_empty() {
                q.impossible = true;
            }
        }
        if let Some(vols) = &q.allowed_volumes {
            if vols.is_empty() {
                q.impossible = true;
            }
        }

        // Order positive/cheaper terms first for early exit.
        q.name_terms.sort_by_key(|t| {
            let cost = match &t.matcher {
                TermMatcher::Suffix(_) | TermMatcher::Prefix(_) => 0u8,
                TermMatcher::Substring(_) => 1u8,
                TermMatcher::Wildcard(_) => 2u8,
            };
            (t.negated as u8, cost)
        });

        q
    }

    pub fn is_match_all(&self) -> bool {
        !self.impossible
            && self.kind == KindFilter::Any
            && self.allowed_exts.is_none()
            && self.excluded_exts.is_empty()
            && self.allowed_volumes.is_none()
            && self.excluded_volumes.is_empty()
            && self.name_terms.is_empty()
            && self.path_terms.is_empty()
    }

    fn merge_kind(&mut self, want: KindFilter) {
        match (self.kind, want) {
            (KindFilter::Any, w) => self.kind = w,
            (a, b) if a == b => {}
            _ => self.impossible = true,
        }
    }
}

fn parse_bare_drive(lower: &str) -> Option<u8> {
    let b = lower.as_bytes();
    if b.len() == 2 && b[0].is_ascii_lowercase() && b[1] == b':' {
        Some(b[0])
    } else if b.len() == 3
        && b[0].is_ascii_lowercase()
        && b[1] == b':'
        && (b[2] == b'\\' || b[2] == b'/')
    {
        Some(b[0])
    } else {
        None
    }
}

/// Split query by whitespace while preserving `"quoted phrases"` (including `!"quoted"`).
fn tokenize(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;

    for ch in input.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
            }
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Fast case-sensitive byte substring search (both inputs are already lowercased).
#[inline]
pub fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    let nlen = needle.len();
    if nlen == 0 {
        return true;
    }
    let hlen = haystack.len();
    if nlen > hlen {
        return false;
    }
    let first = needle[0];
    if nlen == 1 {
        return haystack.contains(&first);
    }
    let last_byte = needle[nlen - 1];
    let last_pos = hlen - nlen;
    let tail = &needle[1..nlen - 1];

    let mut i = 0usize;
    while i <= last_pos {
        // Fast scan for the first byte.
        let mut found = None;
        let scan = &haystack[i..=last_pos];
        for (off, &b) in scan.iter().enumerate() {
            if b == first {
                found = Some(i + off);
                break;
            }
        }
        let Some(pos) = found else {
            return false;
        };
        if haystack[pos + nlen - 1] == last_byte && &haystack[pos + 1..pos + nlen - 1] == tail {
            return true;
        }
        i = pos + 1;
    }
    false
}

/// Iterative linear-time glob matcher for `*` (0+ bytes) and `?` (1 UTF-8 char or byte).
/// Avoids recursion and exponential backtracking completely.
#[inline]
pub fn wildcard_match(pattern: &[u8], text: &[u8]) -> bool {
    let mut p = 0usize;
    let mut t = 0usize;
    let mut star_p: Option<usize> = None;
    let mut star_t = 0usize;

    while t < text.len() {
        if p < pattern.len() && (pattern[p] == b'?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star_p = Some(p);
            p += 1;
            star_t = t;
        } else if let Some(sp) = star_p {
            p = sp + 1;
            star_t += 1;
            t = star_t;
        } else {
            return false;
        }
    }

    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}

/// Match a wildcard pattern anywhere inside a full path (adds implicit leading/trailing `*` if absent).
#[inline]
fn wildcard_match_substring(pattern: &[u8], text: &[u8]) -> bool {
    if pattern.starts_with(b"*") && pattern.ends_with(b"*") {
        return wildcard_match(pattern, text);
    }
    // Small stack buffer for typical path patterns to avoid heap allocation.
    let mut stack = [0u8; 256];
    let need = pattern.len() + 2;
    if need <= stack.len() {
        let mut idx = 0;
        if !pattern.starts_with(b"*") {
            stack[idx] = b'*';
            idx += 1;
        }
        stack[idx..idx + pattern.len()].copy_from_slice(pattern);
        idx += pattern.len();
        if !pattern.ends_with(b"*") {
            stack[idx] = b'*';
            idx += 1;
        }
        wildcard_match(&stack[..idx], text)
    } else {
        let mut v = Vec::with_capacity(need);
        if !pattern.starts_with(b"*") {
            v.push(b'*');
        }
        v.extend_from_slice(pattern);
        if !pattern.ends_with(b"*") {
            v.push(b'*');
        }
        wildcard_match(&v, text)
    }
}
