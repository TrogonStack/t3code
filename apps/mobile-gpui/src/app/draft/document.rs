use gpui::Window;

pub(super) fn open_workspace(
    window: &Window,
    name: &str,
    asset: &reqwest::Url,
    back: &str,
    failure: &str,
) -> bool {
    #[cfg(all(target_os = "ios", not(test)))]
    {
        use std::ffi::{CString, c_char, c_void};
        unsafe extern "C" {
            fn t3_workspace_document(
                host: *mut c_void,
                name: *const c_char,
                asset: *const c_char,
                back: *const c_char,
                failure: *const c_char,
            ) -> bool;
        }
        let (Some(host), Ok(name), Ok(asset), Ok(back), Ok(failure)) = (
            crate::app::glass::native::host(window),
            CString::new(name),
            CString::new(asset.as_str()),
            CString::new(back),
            CString::new(failure),
        ) else {
            return false;
        };
        unsafe {
            t3_workspace_document(
                host,
                name.as_ptr(),
                asset.as_ptr(),
                back.as_ptr(),
                failure.as_ptr(),
            )
        }
    }
    #[cfg(any(not(target_os = "ios"), test))]
    {
        let _ = (window, name, asset, back, failure);
        false
    }
}

fn extension(path: &str) -> String {
    path.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

pub(super) fn supports(path: &str) -> bool {
    matches!(
        extension(path).as_str(),
        "md" | "markdown" | "mdx" | "htm" | "html" | "csv" | "tsv"
    )
}

#[cfg(any(target_os = "ios", test))]
fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(any(target_os = "ios", test))]
fn records(text: &str, delimiter: u8) -> impl Iterator<Item = csv::StringRecord> + '_ {
    csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(text.as_bytes())
        .into_records()
        .map_while(Result::ok)
}

#[cfg(any(target_os = "ios", test))]
fn detect(text: &str, truncated: bool) -> u8 {
    let mut rows = records(text, b';');
    let Some(header) = rows.next().filter(|h| h.len() > 1) else {
        return b',';
    };
    let mut commas = records(text, b',');
    let width = commas.next().map_or(1, |h| h.len());
    let mut count = 0;
    for row in rows.take(100) {
        if row.len() != header.len() {
            return b',';
        }
        count += 1;
        if width == 1 || commas.next().is_none_or(|r| r.len() != width) {
            return b';';
        }
    }
    if count == 0 && (width == 1 || (!truncated && header.len() > width)) {
        b';'
    } else {
        b','
    }
}

#[cfg(any(target_os = "ios", test))]
fn render(path: &str, text: &str, truncated: bool, notice: &str) -> String {
    use pulldown_cmark::{Event, Options, Parser, html};
    let mut body = String::new();
    let ext = extension(path);
    match ext.as_str() {
        "csv" | "tsv" => {
            let text = text.trim_start_matches('\u{feff}');
            let delimiter = if ext == "tsv" {
                b'\t'
            } else {
                detect(text, truncated)
            };
            let mut partial = truncated;
            body.push_str("<table>");
            for (i, row) in records(text, delimiter).take(101).enumerate() {
                if i == 100 {
                    partial = true;
                    break;
                }
                partial |= row.len() > 30;
                body.push_str("<tr>");
                for cell in row.iter().take(30) {
                    let mut units = 0;
                    let value = cell
                        .chars()
                        .take_while(|c| {
                            units += c.len_utf16();
                            units <= 2000
                        })
                        .collect::<String>();
                    partial |= value.len() != cell.len();
                    body.push_str(if i == 0 { "<th>" } else { "<td>" });
                    body.push_str(&escape(&value));
                    body.push_str(if i == 0 { "</th>" } else { "</td>" });
                }
                body.push_str("</tr>");
            }
            body.push_str("</table>");
            if partial {
                body.insert_str(0, &format!("<p>{}</p>", escape(notice)));
            }
        }
        "html" | "htm" => body.push_str(text),
        _ => {
            let events = Parser::new_ext(
                text,
                Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
            )
            .filter(|event| !matches!(event, Event::Html(_) | Event::InlineHtml(_)));
            html::push_html(&mut body, events);
        }
    }
    let style = if matches!(ext.as_str(), "html" | "htm") {
        ""
    } else {
        "<style>:root{color-scheme:light dark}body{font: -apple-system-body;margin:16px;overflow-wrap:anywhere}table{border-collapse:collapse}td,th{min-width:10rem;max-width:18rem;white-space:pre-wrap;border:1px solid #8885;padding:8px 12px;text-align:left}th{background:#8882}img{max-width:100%}pre{overflow:auto}</style>"
    };
    format!(
        r#"<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; form-action 'none'; base-uri 'none'">{style}{body}"#
    )
}

#[cfg(all(target_os = "ios", not(test)))]
pub(super) fn open(window: &Window, path: &str, text: &str, truncated: bool, notice: &str) -> bool {
    use std::ffi::c_void;
    unsafe extern "C" {
        fn t3_document_open(
            host: *mut c_void,
            title: *const u8,
            title_len: usize,
            body: *const u8,
            body_len: usize,
        ) -> bool;
    }
    let Some(host) = crate::app::glass::native::host(window) else {
        return false;
    };
    let body = render(path, text, truncated, notice);
    unsafe { t3_document_open(host, path.as_ptr(), path.len(), body.as_ptr(), body.len()) }
}

#[cfg(any(not(target_os = "ios"), test))]
pub(super) fn open(_: &Window, _: &str, _: &str, _: bool, _: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_handles_regional_separators_quotes_and_limits() {
        let html = render(
            "a.CSV",
            "\u{feff}city;amount\r\n\"a;b\";1,25\r\n<c>;2,34",
            false,
            "partial",
        );
        assert!(html.contains("<td>a;b</td><td>1,25</td>") && html.contains("&lt;c&gt;"));
        let html = render("a.tsv", &"a\tb\n".repeat(101), false, "partial");
        assert_eq!(html.matches("<tr>").count(), 100);
        assert!(html.contains("<p>partial</p>"));
    }
    #[test]
    fn rich_documents_have_no_remote_content_or_script_permission() {
        let html = render("a.md", "**Bold**\n\n<script>alert(0)</script>", false, "");
        assert!(html.contains("<strong>Bold</strong>") && !html.contains("<script>"));
        assert!(render("a.htm", "<p>x", false, "").contains("default-src 'none'"));
    }
}
