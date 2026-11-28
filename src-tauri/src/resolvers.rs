//! Resolve provider share pages (Google Drive, MediaFire) into direct
//! download URLs without a browser. Hand-written, bounded parsing only — no
//! DOM, no eval, no unbounded reads. Resolved URLs must still pass Link::parse
//! and every normal engine check.

use url::Url;

use crate::link::Link;

/// Host allowlists for resolution. Production uses the real providers; tests
/// may point every list at a local fixture host.
#[derive(Clone)]
pub struct Resolver {
    /// Hosts whose pages are treated as Google Drive share/confirm pages.
    drive_pages: Vec<String>,
    /// Hosts allowed as `download-form` action targets.
    drive_forms: Vec<String>,
    /// Host suffixes allowed for any resolved Google download URL.
    google_hosts: Vec<String>,
    /// Hosts whose pages are treated as MediaFire share pages.
    mediafire_pages: Vec<String>,
    /// Extra hosts allowed as direct file targets (test overrides; real
    /// MediaFire file hosts are matched by the `download*` pattern instead).
    file_hosts: Vec<String>,
}

impl Resolver {
    pub fn new() -> Self {
        Self {
            drive_pages: vec![
                "drive.google.com".to_owned(),
                "docs.google.com".to_owned(),
                "drive.usercontent.google.com".to_owned(),
            ],
            drive_forms: vec![
                "drive.usercontent.google.com".to_owned(),
                "docs.google.com".to_owned(),
            ],
            google_hosts: vec!["google.com".to_owned(), "googleusercontent.com".to_owned()],
            mediafire_pages: vec!["mediafire.com".to_owned(), "m.mediafire.com".to_owned()],
            file_hosts: vec![],
        }
    }

    #[cfg(test)]
    pub fn for_test(hosts: Vec<String>) -> Self {
        Self {
            drive_pages: hosts.clone(),
            drive_forms: hosts.clone(),
            google_hosts: hosts.clone(),
            mediafire_pages: hosts.clone(),
            file_hosts: hosts,
        }
    }

    /// Rewrite a known share-page URL into its direct-download endpoint
    /// without any HTTP request (Google Drive only).
    pub fn rewrite(&self, url: &Url) -> Option<Url> {
        let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
        if !matches_host(&host, &self.drive_pages) {
            return None;
        }
        let id = drive_id(url)?;
        Url::parse(&format!(
            "https://drive.usercontent.google.com/download?id={id}&export=download"
        ))
        .ok()
    }

    /// Whether this host's HTML pages are worth fetching for resolution
    /// (Google Drive or MediaFire share pages). Other share hosts keep
    /// failing fast to requires_browser without a request.
    pub fn resolvable_page(&self, url: &Url) -> bool {
        url.host_str().is_some_and(|host| {
            let host = host.trim_end_matches('.').to_ascii_lowercase();
            matches_host(&host, &self.drive_pages) || self.mediafire_page(&host)
        })
    }

    /// Extract a direct download URL from an HTML page. `url` is the page's
    /// final URL after redirects.
    pub fn resolve(&self, url: &Url, html: &str) -> Option<Url> {
        let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
        if matches_host(&host, &self.drive_pages)
            && let Some(url) = self.drive(html)
        {
            return Some(url);
        }
        if self.mediafire_page(&host) {
            return self.mediafire(html);
        }
        None
    }

    fn mediafire_page(&self, host: &str) -> bool {
        matches_host(host, &self.mediafire_pages)
    }

    fn google_host(&self, url: &Url) -> bool {
        url.host_str().is_some_and(|host| {
            let host = host.trim_end_matches('.').to_ascii_lowercase();
            self.google_hosts
                .iter()
                .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
                || self.file_hosts.contains(&host)
        })
    }

    fn mediafire_file_host(&self, url: &Url) -> bool {
        url.host_str().is_some_and(|host| {
            let host = host.trim_end_matches('.').to_ascii_lowercase();
            (host == "mediafire.com" || host.ends_with(".mediafire.com"))
                && host.split('.').next().is_some_and(|label| {
                    label.starts_with("download") && label.len() > "download".len()
                })
                || self.file_hosts.contains(&host)
        })
    }

    fn checked(&self, candidate: &str, allowed: impl Fn(&Url) -> bool) -> Option<Url> {
        let link = Link::parse(candidate).ok()?;
        allowed(&link.parsed).then_some(link.parsed)
    }

    // (a) <form id="download-form"> + hidden inputs; (b) /uc?export=download
    // href; (c) "downloadUrl":"..." JSON field. Anything else (quota,
    // permission, virus-scan pages) yields no resolution.
    fn drive(&self, html: &str) -> Option<Url> {
        if let Some(url) = self.drive_form(html) {
            return Some(url);
        }
        if let Some(url) = self.drive_href(html) {
            return Some(url);
        }
        self.drive_url_field(html)
    }

    fn drive_form(&self, html: &str) -> Option<Url> {
        let form = find_tag(html, "form", |tag| tag.contains("id=\"download-form\""))?;
        let action = attr(form.text, "action")?;
        let end = html[form.end..]
            .find("</form>")
            .map(|index| form.end + index)
            .unwrap_or(html.len());
        let mut params = Vec::new();
        let mut at = form.end;
        while let Some(input) = find_tag_in(html, "input", at, end) {
            if attr(input.text, "type").is_some_and(|kind| kind == "hidden")
                && let (Some(name), Some(value)) =
                    (attr(input.text, "name"), attr(input.text, "value"))
            {
                params.push(format!("{name}={value}"));
            }
            at = input.end;
        }
        let separator = if action.contains('?') { "&" } else { "?" };
        let target = format!("{action}{separator}{}", params.join("&"));
        let link = Link::parse(&target).ok()?;
        link.parsed
            .host_str()
            .is_some_and(|host| {
                let host = host.trim_end_matches('.').to_ascii_lowercase();
                self.drive_forms.contains(&host) || self.file_hosts.contains(&host)
            })
            .then_some(link.parsed)
    }

    fn drive_href(&self, html: &str) -> Option<Url> {
        let mut at = 0;
        while let Some(start) = html[at..].find("href=\"/uc?") {
            let value_start = at + start + "href=\"".len();
            let end = html[value_start..].find('"')? + value_start;
            let href = decode_entities(&html[value_start..end]);
            if href.contains("export=download") {
                return self.checked(&format!("https://docs.google.com{href}"), |url| {
                    self.google_host(url)
                });
            }
            at = end;
        }
        None
    }

    fn drive_url_field(&self, html: &str) -> Option<Url> {
        const KEY: &str = "\"downloadUrl\":\"";
        let start = html.find(KEY)? + KEY.len();
        let end = html[start..].find('"')? + start;
        let unescaped = unescape_js(&html[start..end]);
        self.checked(&unescaped, |url| self.google_host(url))
    }

    // <a id="downloadButton" href="https://download*.mediafire.com/..."> or a
    // base64 `data-scrambled-url` pointing at the same kind of host.
    fn mediafire(&self, html: &str) -> Option<Url> {
        let anchor = find_tag(html, "a", |tag| tag.contains("id=\"downloadButton\""))?;
        if let Some(href) = attr(anchor.text, "href")
            && let Some(url) = self.checked(&href, |url| self.mediafire_file_host(url))
        {
            return Some(url);
        }
        let scrambled = attr(anchor.text, "data-scrambled-url")?;
        use base64::{Engine, engine::general_purpose::STANDARD};
        let decoded = STANDARD.decode(scrambled).ok()?;
        let decoded = String::from_utf8(decoded).ok()?;
        self.checked(&decoded, |url| self.mediafire_file_host(url))
    }
}

fn drive_id(url: &Url) -> Option<String> {
    if let Some(id) = url
        .query_pairs()
        .find(|(key, _)| key == "id")
        .map(|(_, id)| id.into_owned())
    {
        return Some(id);
    }
    let segments: Vec<&str> = url.path_segments()?.collect();
    let at = segments.iter().position(|segment| *segment == "d")?;
    segments
        .get(at + 1)
        .filter(|id| !id.is_empty())
        .map(|id| (*id).to_owned())
}

fn matches_host(host: &str, list: &[String]) -> bool {
    list.iter()
        .any(|candidate| host == *candidate || host.ends_with(&format!(".{candidate}")))
}

/// A parsed HTML tag: the full `<name ...>` span and the offset just past it.
struct Tag<'a> {
    text: &'a str,
    end: usize,
}

fn find_tag_in<'a>(html: &'a str, name: &str, from: usize, until: usize) -> Option<Tag<'a>> {
    let needle = format!("<{name}");
    let start = from + html[from..until].find(&needle)?;
    let end = html[start..until].find('>')? + start + 1;
    Some(Tag {
        text: &html[start..end],
        end,
    })
}

fn find_tag<'a>(html: &'a str, name: &str, predicate: impl Fn(&str) -> bool) -> Option<Tag<'a>> {
    let needle = format!("<{name}");
    let mut at = 0;
    while let Some(offset) = html[at..].find(&needle) {
        let start = at + offset;
        let end = html[start..].find('>')? + start + 1;
        let tag = &html[start..end];
        if predicate(tag) {
            return Some(Tag { text: tag, end });
        }
        at = end;
    }
    None
}

/// Read `name="value"` or `name='value'` off a tag and decode entities.
fn attr(tag: &str, name: &str) -> Option<String> {
    let needle = format!(" {name}=");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let quote = rest.as_bytes().first().copied()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let end = rest[1..].find(quote as char)? + 1;
    Some(decode_entities(&rest[1..end]))
}

/// Decode the common HTML entities left to right in a single pass.
fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        if let Some(end) = tail.find(';').filter(|end| *end <= 10) {
            let (decoded, consumed) = match &tail[..=end] {
                "&amp;" => ("&", 5),
                "&quot;" => ("\"", 6),
                "&#39;" => ("'", 5),
                "&lt;" => ("<", 4),
                "&gt;" => (">", 4),
                _ => {
                    out.push('&');
                    rest = &tail[1..];
                    continue;
                }
            };
            out.push_str(decoded);
            rest = &tail[consumed..];
        } else {
            out.push('&');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Unescape the JSON-style escapes Google embeds in `downloadUrl`.
fn unescape_js(value: &str) -> String {
    let mut out = value.replace("\\u003d", "=").replace("\\u0026", "&");
    out = out.replace("\\/", "/").replace("\\\\", "\\");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORM_PAGE: &str = r#"<!DOCTYPE html><html><body>
        <form id="download-form" action="https://drive.usercontent.google.com/download" method="get">
        <input type="hidden" name="id" value="abc123">
        <input type="hidden" name="export" value="download">
        <input type="hidden" name="confirm" value="t&amp;token">
        <input type="hidden" name="uuid" value="u-1">
        </form></body></html>"#;

    #[test]
    fn resolves_the_drive_download_form_with_all_hidden_fields() {
        let resolver = Resolver::new();
        let url =
            Url::parse("https://drive.usercontent.google.com/download?id=abc123&export=download")
                .unwrap();
        let resolved = resolver.resolve(&url, FORM_PAGE).unwrap();
        assert_eq!(
            resolved.as_str(),
            "https://drive.usercontent.google.com/download?id=abc123&export=download&confirm=t&token&uuid=u-1"
        );
    }

    #[test]
    fn rejects_a_download_form_action_on_a_foreign_host() {
        let resolver = Resolver::new();
        let html = FORM_PAGE.replace(
            "https://drive.usercontent.google.com/download",
            "https://evil.example/download",
        );
        let url = Url::parse("https://drive.google.com/file/d/abc123/view").unwrap();
        assert!(resolver.resolve(&url, &html).is_none());
    }

    #[test]
    fn resolves_uc_export_links_and_download_url_fields() {
        let resolver = Resolver::new();
        let url = Url::parse("https://drive.google.com/file/d/abc123/view").unwrap();
        let html =
            r#"<html><a href="/uc?export=download&amp;id=abc123&amp;confirm=t">get</a></html>"#;
        assert_eq!(
            resolver.resolve(&url, html).unwrap().as_str(),
            "https://docs.google.com/uc?export=download&id=abc123&confirm=t"
        );
        let html = r#"<html><script>x={"downloadUrl":"https:\/\/doc-0-68-docs.googleusercontent.com\/docs\/ds\/f?e=download\u0026token\u003dx"}</script></html>"#;
        assert_eq!(
            resolver.resolve(&url, html).unwrap().as_str(),
            "https://doc-0-68-docs.googleusercontent.com/docs/ds/f?e=download&token=x"
        );
    }

    #[test]
    fn quota_and_error_pages_resolve_to_nothing() {
        let resolver = Resolver::new();
        let url = Url::parse("https://drive.usercontent.google.com/download?id=x&export=download")
            .unwrap();
        assert!(
            resolver
                .resolve(&url, "<html><body>Sorry, quota exceeded</body></html>")
                .is_none()
        );
    }

    #[test]
    fn rewrites_drive_share_links_without_a_request() {
        let resolver = Resolver::new();
        for share in [
            "https://drive.google.com/file/d/AbC-123_/view?usp=sharing",
            "https://drive.google.com/open?id=AbC-123_",
            "https://drive.google.com/uc?id=AbC-123_&export=download",
            "https://docs.google.com/uc?id=AbC-123_",
        ] {
            let resolved = resolver.rewrite(&Url::parse(share).unwrap()).unwrap();
            assert_eq!(
                resolved.as_str(),
                "https://drive.usercontent.google.com/download?id=AbC-123_&export=download"
            );
        }
        assert!(
            resolver
                .rewrite(&Url::parse("https://www.mediafire.com/file/x/y").unwrap())
                .is_none()
        );
    }

    #[test]
    fn resolves_mediafire_button_and_scrambled_urls_only_on_file_hosts() {
        let resolver = Resolver::new();
        let url = Url::parse("https://www.mediafire.com/file/abc/file.zip").unwrap();
        let html = r#"<a class="input popsok" id="downloadButton" href="https://download2289.mediafire.com/abc/file.zip">Download</a>"#;
        assert_eq!(
            resolver.resolve(&url, html).unwrap().as_str(),
            "https://download2289.mediafire.com/abc/file.zip"
        );
        use base64::{Engine, engine::general_purpose::STANDARD};
        let scrambled = STANDARD.encode("https://download1.mediafire.com/xyz/file.zip");
        let html = format!(
            r##"<a id="downloadButton" href="#" data-scrambled-url="{scrambled}">Download</a>"##
        );
        assert_eq!(
            resolver.resolve(&url, &html).unwrap().as_str(),
            "https://download1.mediafire.com/xyz/file.zip"
        );
        let html = r#"<a id="downloadButton" href="https://evil.example/file.zip">Download</a>"#;
        assert!(resolver.resolve(&url, html).is_none());
    }
}
