use percent_encoding::percent_decode_str;
use url::Url;

use crate::fault::{Fault, Result};

const LABEL_LIMIT: usize = 120;
const URL_LIMIT: usize = 16 * 1024;

pub struct Link<'a> {
    pub original: &'a str,
    pub parsed: Url,
}

pub fn safe_character(c: char) -> bool {
    !c.is_control()
        && !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub fn name(input: &str) -> Result<&str> {
    let value = input.trim();
    if value.is_empty() || value.chars().count() > LABEL_LIMIT || !value.chars().all(safe_character)
    {
        return Err(Fault::INVALID_NAME);
    }
    Ok(value)
}

impl<'a> Link<'a> {
    pub fn parse(input: &'a str) -> Result<Self> {
        let original = input.trim();
        let (_, rest) = original.split_once("://").ok_or(Fault::INVALID_URL)?;
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if authority.is_empty()
            || authority.contains('@')
            || original.len() > URL_LIMIT
            || original
                .chars()
                .any(|c| c.is_whitespace() || c == '\\' || !safe_character(c))
            || original.bytes().enumerate().any(|(i, byte)| {
                byte == b'%'
                    && !original
                        .as_bytes()
                        .get(i + 1..i + 3)
                        .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit))
            })
        {
            return Err(Fault::INVALID_URL);
        }
        let parsed = Url::parse(original).map_err(|_| Fault::INVALID_URL)?;
        if !is_http(&parsed) {
            return Err(Fault::INVALID_URL);
        }
        Ok(Self { original, parsed })
    }

    pub fn host(&self) -> &str {
        self.parsed
            .host_str()
            .expect("validated HTTP URL has a host")
    }

    pub fn label(&self, input: &str) -> Result<String> {
        if !input.trim().is_empty() {
            return Ok(name(input)?.to_owned());
        }
        let segment = self
            .parsed
            .path_segments()
            .and_then(|mut segments| segments.rfind(|segment| !segment.is_empty()))
            .unwrap_or_default();
        let decoded = percent_decode_str(segment).decode_utf8_lossy();
        let safe: String = decoded
            .chars()
            .filter(|&c| safe_character(c))
            .take(LABEL_LIMIT)
            .collect();
        Ok(if safe.trim().is_empty() {
            self.host().chars().take(LABEL_LIMIT).collect()
        } else {
            safe.trim().to_owned()
        })
    }
}

pub fn is_http(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_http_and_preserves_signed_input_without_exposing_query_in_label() {
        let original = "HTTPS://Example.COM/A%20file.zip/?token=X%2fy+z#keep";
        let padded = format!("  {original}  ");
        let link = Link::parse(&padded).unwrap();
        assert_eq!(link.original, original);
        assert_eq!(link.label("").unwrap(), "A file.zip");
        let root = Link::parse("https://example.com/?token=secret").unwrap();
        assert_eq!(root.label("").unwrap(), "example.com");
    }

    #[test]
    fn rejects_non_http_credentials_and_permissive_parser_edge_cases() {
        for input in [
            "ftp://example.com/file",
            "file:///example.com",
            "https:example.com",
            "https:///example.com",
            "https://",
            "https://@example.com/file",
            "https://user:password@example.com",
            "https://example.com/a b",
            "https://example.com\\file",
            "https://ex\tample.com",
            "http://host:99999/",
            "http://host/%wrong",
        ] {
            assert!(matches!(Link::parse(input), Err(Fault::INVALID_URL)));
        }
    }

    #[test]
    fn strips_decoded_controls_and_rejects_empty_or_oversize_renames() {
        let link = Link::parse("http://example.com/%1b%00%E2%80%AE").unwrap();
        assert_eq!(link.label("").unwrap(), "example.com");
        assert_eq!(name("   "), Err(Fault::INVALID_NAME));
        assert_eq!(name(&"x".repeat(121)), Err(Fault::INVALID_NAME));
        assert_eq!(name("  Course archives "), Ok("Course archives"));
    }
}
