use sha2::{Digest, Sha256};

pub fn compute_hash(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn clean_html_entities(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .trim()
        .to_string()
}

/// Turns an Anki field's HTML into one line of plain text: drops tags (block-level
/// tags such as `<div>` and `<br>` become spaces), decodes the entities that
/// [`clean_html_entities`] knows, and collapses runs of whitespace.
pub fn html_to_text(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        text.push_str(&rest[..start]);
        let Some(len) = rest[start..].find('>') else {
            // A '<' that never closes is literal text.
            rest = &rest[start..];
            break;
        };
        if is_block_tag(&rest[start + 1..start + len]) {
            text.push(' ');
        }
        rest = &rest[start + len + 1..];
    }
    text.push_str(rest);
    clean_html_entities(&text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_block_tag(tag: &str) -> bool {
    let name = tag
        .trim_start_matches('/')
        .split(|c: char| !c.is_ascii_alphanumeric())
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(
        name.as_str(),
        "br" | "div"
            | "p"
            | "li"
            | "ul"
            | "ol"
            | "tr"
            | "td"
            | "th"
            | "table"
            | "hr"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "pre"
    )
}

#[cfg(test)]
mod tests {
    use super::html_to_text;

    #[test]
    fn block_tags_and_nbsp_become_single_spaces() {
        let html =
            "jar です。<div><br></div><div>1. 名詞：瓶</div><div>&nbsp; &nbsp; はちみつ一瓶</div>";
        assert_eq!(html_to_text(html), "jar です。 1. 名詞：瓶 はちみつ一瓶");
    }

    #[test]
    fn inline_tags_do_not_split_words() {
        assert_eq!(html_to_text("<b>rule</b> out"), "rule out");
        assert_eq!(html_to_text("in<i>hind</i>sight"), "inhindsight");
        assert_eq!(
            html_to_text(r#"[<a href="https://example.com/?q=a&amp;b">1</a>]"#),
            "[1]"
        );
    }

    #[test]
    fn entities_are_decoded_after_tags_are_removed() {
        assert_eq!(html_to_text("a &lt;b&gt; c"), "a <b> c");
    }

    #[test]
    fn unclosed_angle_bracket_is_kept() {
        assert_eq!(html_to_text("a < b"), "a < b");
    }
}
