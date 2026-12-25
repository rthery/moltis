//! The photos of a chat, kept in its messages and read one by one by the page.

use {base64::Engine, serde_json::Value};

const KINDS: [(&str, &str); 4] = [
    ("data:image/jpeg;base64,", "photo.jpg"),
    ("data:image/png;base64,", "photo.png"),
    ("data:image/webp;base64,", "photo.webp"),
    ("data:image/gif;base64,", "photo.gif"),
];

fn kind(url: &str) -> Option<(&'static str, &str)> {
    KINDS
        .iter()
        .find_map(|(prefix, name)| Some((*name, url.strip_prefix(prefix)?)))
}

/// Puts an address in place of each photo. `history` carries its indexes.
pub(super) fn link(session_key: &str, history: &mut [Value]) {
    let key: String = url::form_urlencoded::byte_serialize(session_key.as_bytes()).collect();
    for message in history {
        let Some(index) = super::history_index(message) else {
            continue;
        };
        // Tells apart two messages that had the same index, before and after a chat is shortened.
        let at = message
            .get("created_at")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let parts = message.get_mut("content").and_then(Value::as_array_mut);
        for (n, part) in parts.into_iter().flatten().enumerate() {
            if let Some(Value::String(url)) = part.pointer_mut("/image_url/url")
                && kind(url).is_some()
            {
                *url = format!("/api/sessions/{key}/photos/{index}/{n}?at={at}");
            }
        }
    }
}

/// The photo at an address made by [`link`]: a file name for its type, and its bytes.
pub(super) fn read(
    history: &[Value],
    message: usize,
    part: usize,
) -> Option<(&'static str, Vec<u8>)> {
    let url = history
        .get(message)?
        .get("content")?
        .get(part)?
        .pointer("/image_url/url")?
        .as_str()?;
    let (name, data) = kind(url)?;
    let data = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    Some((name, data))
}

#[cfg(test)]
mod tests {
    use {super::*, serde_json::json};

    #[test]
    fn a_photo_is_read_at_its_address() {
        let photo = |url: &str| json!({ "type": "image_url", "image_url": { "url": url } });
        let stored = vec![
            json!({ "role": "assistant", "content": "" }),
            json!({ "role": "user", "created_at": 5, "content": [
                { "type": "text", "text": "look" },
                photo("data:image/png;base64,AQID"),
                photo("data:image/svg+xml;base64,AQID"),
            ] }),
        ];
        let mut shown = super::super::filter_ui_history(stored.clone());
        link("session:a", &mut shown);
        assert_eq!(
            shown[0]
                .pointer("/content/1/image_url/url")
                .and_then(Value::as_str),
            Some("/api/sessions/session%3Aa/photos/1/1?at=5")
        );
        assert_eq!(
            shown[0].pointer("/content/2"),
            stored[1].pointer("/content/2")
        );
        assert_eq!(read(&stored, 1, 1), Some(("photo.png", vec![1, 2, 3])));
        for (message, part) in [(0, 0), (1, 0), (1, 2), (1, 9), (7, 0)] {
            assert_eq!(read(&stored, message, part), None);
        }
    }
}
