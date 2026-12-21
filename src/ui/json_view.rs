use crate::domain::model::Variable;
use eframe::egui;

pub use crate::domain::json_display::json_path;

/// A small hand-written JSON highlighter (not a general syntax-highlighting
/// engine like syntect) — keeps the binary lightweight, and JSON's grammar
/// is simple enough that a general engine would be overkill. Used for the
/// request body editor; the response body uses egui_json_tree instead, which
/// gives real per-node folding.
///
/// With `variables`, each `{{variable}}` inside a string value is coloured as
/// [`crate::ui::highlight::variables`] colours it (defined or undefined).
pub fn highlight_json(text: &str, variables: Option<&[Variable]>) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let font_id = egui::FontId::monospace(13.0);

    let [color_punct, color_key, color_string, color_number, color_literal, color_default] = crate::ui::theme::palette().json;

    let append = |job: &mut egui::text::LayoutJob, s: &str, color: egui::Color32| {
        job.append(
            s,
            0.0,
            egui::TextFormat {
                font_id: font_id.clone(),
                color,
                ..Default::default()
            },
        );
    };

    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let n = chars.len();
    let mut idx = 0;

    while idx < n {
        let (byte_pos, ch) = chars[idx];

        if ch.is_whitespace() {
            let start = byte_pos;
            let mut end = byte_pos + ch.len_utf8();
            idx += 1;
            while idx < n && chars[idx].1.is_whitespace() {
                end = chars[idx].0 + chars[idx].1.len_utf8();
                idx += 1;
            }
            append(&mut job, &text[start..end], color_default);
            continue;
        }

        if ch == '"' {
            let start = byte_pos;
            let mut end = byte_pos + 1;
            idx += 1;
            let mut escaped = false;
            while idx < n {
                let (bp, c) = chars[idx];
                end = bp + c.len_utf8();
                idx += 1;
                if escaped {
                    escaped = false;
                    continue;
                }
                if c == '\\' {
                    escaped = true;
                    continue;
                }
                if c == '"' {
                    break;
                }
            }
            let mut lookahead = idx;
            while lookahead < n && chars[lookahead].1.is_whitespace() {
                lookahead += 1;
            }
            let is_key = lookahead < n && chars[lookahead].1 == ':';
            match variables {
                Some(vars) if !is_key => {
                    let coloured = crate::ui::highlight::variables(&text[start..end], color_string, &font_id, vars);
                    for s in &coloured.sections {
                        append(&mut job, &coloured.text[s.byte_range.start.0..s.byte_range.end.0], s.format.color);
                    }
                }
                _ => append(
                    &mut job,
                    &text[start..end],
                    if is_key { color_key } else { color_string },
                ),
            }
            continue;
        }

        if matches!(ch, '{' | '}' | '[' | ']' | ',' | ':') {
            let start = byte_pos;
            let end = byte_pos + ch.len_utf8();
            idx += 1;
            append(&mut job, &text[start..end], color_punct);
            continue;
        }

        if ch == '-' || ch.is_ascii_digit() {
            let start = byte_pos;
            let mut end = byte_pos + ch.len_utf8();
            idx += 1;
            while idx < n {
                let (bp, c) = chars[idx];
                if c.is_ascii_digit() || c == '.' || c == 'e' || c == 'E' || c == '+' || c == '-' {
                    end = bp + c.len_utf8();
                    idx += 1;
                } else {
                    break;
                }
            }
            append(&mut job, &text[start..end], color_number);
            continue;
        }

        if ch.is_alphabetic() {
            let start = byte_pos;
            let mut end = byte_pos + ch.len_utf8();
            idx += 1;
            while idx < n && chars[idx].1.is_alphanumeric() {
                end = chars[idx].0 + chars[idx].1.len_utf8();
                idx += 1;
            }
            let word = &text[start..end];
            let color = if word == "true" || word == "false" || word == "null" {
                color_literal
            } else {
                color_default
            };
            append(&mut job, word, color);
            continue;
        }

        let start = byte_pos;
        let end = byte_pos + ch.len_utf8();
        idx += 1;
        append(&mut job, &text[start..end], color_default);
    }

    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlighter_never_drops_or_reorders_text() {
        for text in [
            "",
            "{\"a\": [1, -2.5e+3, true, null, \"x\\\"y\"]}",
            "{\"unterminated\": \"abc",
            "{\"emoji\": \"héllo 🚀 世界\"}",
            "garbage ~!@ {{ ]] 12abc",
        ] {
            assert_eq!(highlight_json(text, None).text, text, "{text:?}");
            assert_eq!(highlight_json(text, Some(&[])).text, text, "{text:?}");
        }
    }

    #[test]
    fn variables_in_json_strings_show_whether_they_will_be_filled_in() {
        let vars = vec![Variable { name: "host".into(), value: String::new(), secret: false, remember: false }];
        let text = "{\"a\": \"{{missing}} and {{host}}\", \"{{key}}\": 1}";
        let job = highlight_json(text, Some(&vars));
        assert_eq!(job.text, text);
        let color = |t: &str| {
            job.sections
                .iter()
                .find(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0] == t)
                .unwrap_or_else(|| panic!("no section {t:?}"))
                .format
                .color
        };
        let palette = crate::ui::theme::palette();
        assert_eq!(color("{{missing}}"), palette.error, "undefined variable is red");
        assert_eq!(color("{{host}}"), palette.accent_text, "defined variable is accent");
    }
}
