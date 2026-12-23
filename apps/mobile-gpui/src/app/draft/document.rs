pub(in crate::app) fn records(
    text: &str,
    delimiter: u8,
) -> impl Iterator<Item = csv::StringRecord> + '_ {
    csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(text.as_bytes())
        .into_records()
        .map_while(Result::ok)
}

pub(in crate::app) fn detect(text: &str, truncated: bool) -> u8 {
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
