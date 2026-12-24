//! Format- and comment-preserving JSON / JSONC surgical editor.
//!
//! Only touches the exact byte span of the target field while leaving all
//! sibling keys, formatting, indentation, trailing commas, `//` line comments
//! and `/* */` block comments verbatim.

#[derive(Debug, thiserror::Error)]
pub enum JsoncError {
    #[error("invalid JSON/JSONC at byte {pos}: {msg}")]
    Syntax { pos: usize, msg: &'static str },
    #[error("expected an object at path `{0}`")]
    NotObject(String),
}

/// Sets a string value at `path` (creating intermediate objects if missing).
pub fn set_string(src: &str, path: &[&str], value: &str) -> Result<String, JsoncError> {
    let encoded = serde_json::to_string(value).expect("string serialization cannot fail");
    set_raw(src, path, &encoded)
}

/// Removes a key at `path` if it exists; returns `src` unchanged if absent.
pub fn remove_key(src: &str, path: &[&str]) -> Result<String, JsoncError> {
    if path.is_empty() || src.trim().is_empty() {
        return Ok(src.to_owned());
    }
    let root = parse_value(src)?;
    let ValueNode::Object(mut obj) = root else {
        return Err(JsoncError::NotObject("$".into()));
    };
    for &seg in &path[..path.len() - 1] {
        let Some(prop) = obj.props.iter().find(|p| p.key == seg) else {
            return Ok(src.to_owned());
        };
        let ValueNode::Object(child) = &prop.value else {
            return Ok(src.to_owned());
        };
        obj = child.clone();
    }
    let target = path[path.len() - 1];
    let Some(idx) = obj.props.iter().position(|p| p.key == target) else {
        return Ok(src.to_owned());
    };
    Ok(delete_property(src, &obj, idx))
}

/// Sets a raw JSON literal at `path` (e.g. `"\"hello\""`, `"{}"`).
fn set_raw(src: &str, path: &[&str], raw_json: &str) -> Result<String, JsoncError> {
    if path.is_empty() {
        return Ok(raw_json.to_owned());
    }
    if src.trim().is_empty() {
        return set_raw("{\n}\n", path, raw_json);
    }
    let root = parse_value(src)?;
    if !matches!(root, ValueNode::Object(_)) {
        return Err(JsoncError::NotObject("$".into()));
    }

    // Walk down `path`, creating missing parent objects one at a time.
    let mut current_src = src.to_owned();
    for depth in 0..path.len() {
        let parsed = parse_value(&current_src)?;
        let ValueNode::Object(mut obj) = parsed else {
            return Err(JsoncError::NotObject("$".into()));
        };
        for &seg in &path[..depth] {
            let prop = obj
                .props
                .iter()
                .find(|p| p.key == seg)
                .ok_or_else(|| JsoncError::NotObject(seg.into()))?;
            let ValueNode::Object(child) = &prop.value else {
                return Err(JsoncError::NotObject(seg.into()));
            };
            obj = child.clone();
        }
        let key = path[depth];
        let is_leaf = depth + 1 == path.len();
        if let Some(prop) = obj.props.iter().find(|p| p.key == key) {
            if is_leaf {
                let (s, e) = prop.value.span();
                let mut next = String::with_capacity(current_src.len() + raw_json.len());
                next.push_str(&current_src[..s]);
                next.push_str(raw_json);
                next.push_str(&current_src[e..]);
                return Ok(next);
            } else if !matches!(prop.value, ValueNode::Object(_)) {
                return Err(JsoncError::NotObject(path[..=depth].join(".")));
            }
        } else {
            let val_to_insert = if is_leaf { raw_json } else { "{}" };
            current_src = insert_property(&current_src, &obj, key, val_to_insert);
            if is_leaf {
                return Ok(current_src);
            }
        }
    }
    Ok(current_src)
}

fn insert_property(src: &str, obj: &ObjectNode, key: &str, raw_value: &str) -> String {
    let encoded_key = serde_json::to_string(key).expect("key serialization cannot fail");
    let multiline = src[obj.open_brace..obj.close_brace].contains('\n');
    let closing_indent = line_indent(src, obj.close_brace);
    let prop_indent = obj
        .props
        .last()
        .map(|p| line_indent(src, p.key_start))
        .unwrap_or_else(|| format!("{closing_indent}  "));

    if obj.props.is_empty() {
        let inner = &src[obj.open_brace + 1..obj.close_brace];
        let has_comment = inner.contains("//") || inner.contains("/*");
        if !multiline && !has_comment {
            let parent_indent = line_indent(src, obj.open_brace);
            let child_indent = format!("{parent_indent}  ");
            let mut out = String::with_capacity(src.len() + encoded_key.len() + raw_value.len() + 16);
            out.push_str(&src[..obj.open_brace + 1]);
            out.push('\n');
            out.push_str(&child_indent);
            out.push_str(&encoded_key);
            out.push_str(": ");
            out.push_str(raw_value);
            out.push('\n');
            out.push_str(&parent_indent);
            out.push_str(&src[obj.close_brace..]);
            return out;
        }
        // Multiline empty object (maybe with comments inside).
        let insert_at = line_start(src, obj.close_brace);
        let mut out = String::with_capacity(src.len() + encoded_key.len() + raw_value.len() + 16);
        out.push_str(&src[..insert_at]);
        out.push_str(&prop_indent);
        out.push_str(&encoded_key);
        out.push_str(": ");
        out.push_str(raw_value);
        out.push('\n');
        out.push_str(&src[insert_at..]);
        return out;
    }

    let last = obj.props.last().expect("non-empty props");
    let (_, last_val_end) = last.value.span();

    if !multiline {
        let mut out = String::with_capacity(src.len() + encoded_key.len() + raw_value.len() + 8);
        out.push_str(&src[..last_val_end]);
        if last.trailing_comma.is_none() {
            out.push(',');
        }
        out.push(' ');
        out.push_str(&encoded_key);
        out.push_str(": ");
        out.push_str(raw_value);
        out.push_str(&src[last_val_end..]);
        return out;
    }

    // Multiline object with at least one property:
    // Ensure a comma right after `last_val_end` (so inline comments stay after the comma),
    // then insert the new line right after the last property's line (or before close_brace).
    let after_last_line = next_line_start(src, last.trailing_comma.map(|c| c + 1).unwrap_or(last_val_end));
    let insert_at = after_last_line.min(line_start(src, obj.close_brace));

    let mut out = String::with_capacity(src.len() + encoded_key.len() + raw_value.len() + 16);
    if last.trailing_comma.is_none() {
        out.push_str(&src[..last_val_end]);
        out.push(',');
        out.push_str(&src[last_val_end..insert_at]);
    } else {
        out.push_str(&src[..insert_at]);
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&prop_indent);
    out.push_str(&encoded_key);
    out.push_str(": ");
    out.push_str(raw_value);
    if last.trailing_comma.is_some() {
        // Keep trailing-comma style if the file used one.
        out.push(',');
    }
    out.push('\n');
    out.push_str(&src[insert_at..]);
    out
}

fn delete_property(src: &str, obj: &ObjectNode, idx: usize) -> String {
    let prop = &obj.props[idx];
    let (_, val_end) = prop.value.span();
    let prop_end = prop.trailing_comma.map(|c| c + 1).unwrap_or(val_end);

    // Check whether this property occupies its own line(s) (no other tokens on the same start/end lines).
    let start_line = line_start(src, prop.key_start);
    let prefix_ws_only = src[start_line..prop.key_start].bytes().all(|b| b == b' ' || b == b'\t');
    let end_line = line_end_after_nl(src, prop_end);
    let suffix_ws_only = src[prop_end..end_line]
        .bytes()
        .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'));

    // If removing the last property that had no trailing comma, and there is a
    // previous property with a comma, strip the previous property's comma so the
    // result remains strict valid JSON (when the input was valid JSON).
    let prev_comma_to_strip = if idx + 1 == obj.props.len() && idx > 0 && prop.trailing_comma.is_none() {
        obj.props[idx - 1].trailing_comma
    } else {
        None
    };

    let (del_start, del_end) = if prefix_ws_only && suffix_ws_only {
        (start_line, end_line)
    } else {
        // Single-line or inline-comment property: delete just key..prop_end (plus following single space).
        let mut e = prop_end;
        if src.as_bytes().get(e) == Some(&b' ') {
            e += 1;
        }
        (prop.key_start, e)
    };

    let mut out = String::with_capacity(src.len());
    if let Some(comma_pos) = prev_comma_to_strip {
        out.push_str(&src[..comma_pos]);
        out.push_str(&src[comma_pos + 1..del_start]);
    } else {
        out.push_str(&src[..del_start]);
    }
    out.push_str(&src[del_end..]);
    out
}

fn line_start(src: &str, pos: usize) -> usize {
    src[..pos].rfind('\n').map_or(0, |i| i + 1)
}

fn line_indent(src: &str, pos: usize) -> String {
    let start = line_start(src, pos);
    src[start..pos]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

fn next_line_start(src: &str, pos: usize) -> usize {
    src[pos..].find('\n').map_or(src.len(), |rel| pos + rel + 1)
}

fn line_end_after_nl(src: &str, pos: usize) -> usize {
    src[pos..].find('\n').map_or(src.len(), |rel| pos + rel + 1)
}

// ------------------------------------------------------------ JSONC parser

#[derive(Debug, Clone)]
enum ValueNode {
    Object(ObjectNode),
    Other(usize, usize),
}

impl ValueNode {
    fn span(&self) -> (usize, usize) {
        match self {
            Self::Object(o) => (o.open_brace, o.close_brace + 1),
            Self::Other(s, e) => (*s, *e),
        }
    }
}

#[derive(Debug, Clone)]
struct ObjectNode {
    open_brace: usize,
    close_brace: usize,
    props: Vec<PropNode>,
}

#[derive(Debug, Clone)]
struct PropNode {
    key: String,
    key_start: usize,
    value: ValueNode,
    trailing_comma: Option<usize>,
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

fn parse_value(src: &str) -> Result<ValueNode, JsoncError> {
    let mut p = Parser {
        src,
        bytes: src.as_bytes(),
        pos: 0,
    };
    p.skip_ws_and_comments()?;
    let val = p.value()?;
    p.skip_ws_and_comments()?;
    if p.pos != p.bytes.len() {
        return Err(JsoncError::Syntax {
            pos: p.pos,
            msg: "trailing characters",
        });
    }
    Ok(val)
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws_and_comments(&mut self) -> Result<(), JsoncError> {
        loop {
            while let Some(b) = self.peek() {
                if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.pos + 1 < self.bytes.len() && self.bytes[self.pos] == b'/' {
                match self.bytes[self.pos + 1] {
                    b'/' => {
                        self.pos += 2;
                        while let Some(b) = self.peek() {
                            self.pos += 1;
                            if b == b'\n' {
                                break;
                            }
                        }
                        continue;
                    }
                    b'*' => {
                        let start = self.pos;
                        self.pos += 2;
                        let mut closed = false;
                        while self.pos + 1 < self.bytes.len() {
                            if self.bytes[self.pos] == b'*' && self.bytes[self.pos + 1] == b'/' {
                                self.pos += 2;
                                closed = true;
                                break;
                            }
                            self.pos += 1;
                        }
                        if !closed {
                            return Err(JsoncError::Syntax {
                                pos: start,
                                msg: "unterminated block comment",
                            });
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            break;
        }
        Ok(())
    }

    fn value(&mut self) -> Result<ValueNode, JsoncError> {
        self.skip_ws_and_comments()?;
        let start = self.pos;
        match self.peek() {
            Some(b'{') => self.object().map(ValueNode::Object),
            Some(b'[') => {
                self.array()?;
                Ok(ValueNode::Other(start, self.pos))
            }
            Some(b'"') => {
                self.string()?;
                Ok(ValueNode::Other(start, self.pos))
            }
            Some(b'-' | b'0'..=b'9') => {
                self.number()?;
                Ok(ValueNode::Other(start, self.pos))
            }
            Some(b't') => {
                self.expect_bytes(b"true")?;
                Ok(ValueNode::Other(start, self.pos))
            }
            Some(b'f') => {
                self.expect_bytes(b"false")?;
                Ok(ValueNode::Other(start, self.pos))
            }
            Some(b'n') => {
                self.expect_bytes(b"null")?;
                Ok(ValueNode::Other(start, self.pos))
            }
            _ => Err(JsoncError::Syntax {
                pos: self.pos,
                msg: "expected JSON value",
            }),
        }
    }

    fn object(&mut self) -> Result<ObjectNode, JsoncError> {
        let open_brace = self.pos;
        self.pos += 1; // '{'
        let mut props = Vec::new();
        loop {
            self.skip_ws_and_comments()?;
            if self.peek() == Some(b'}') {
                let close_brace = self.pos;
                self.pos += 1;
                return Ok(ObjectNode {
                    open_brace,
                    close_brace,
                    props,
                });
            }
            let key_start = self.pos;
            let key = self.string()?;
            self.skip_ws_and_comments()?;
            if self.peek() != Some(b':') {
                return Err(JsoncError::Syntax {
                    pos: self.pos,
                    msg: "expected ':' after object key",
                });
            }
            self.pos += 1;
            let value = self.value()?;
            self.skip_ws_and_comments()?;
            let trailing_comma = if self.peek() == Some(b',') {
                let c = self.pos;
                self.pos += 1;
                Some(c)
            } else {
                None
            };
            props.push(PropNode {
                key,
                key_start,
                value,
                trailing_comma,
            });
            if trailing_comma.is_none() {
                self.skip_ws_and_comments()?;
                if self.peek() == Some(b'}') {
                    let close_brace = self.pos;
                    self.pos += 1;
                    return Ok(ObjectNode {
                        open_brace,
                        close_brace,
                        props,
                    });
                }
                return Err(JsoncError::Syntax {
                    pos: self.pos,
                    msg: "expected ',' or '}' in object",
                });
            }
        }
    }

    fn array(&mut self) -> Result<(), JsoncError> {
        self.pos += 1; // '['
        loop {
            self.skip_ws_and_comments()?;
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(());
            }
            let _ = self.value()?;
            self.skip_ws_and_comments()?;
            if self.peek() == Some(b',') {
                self.pos += 1;
            } else if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(());
            } else {
                return Err(JsoncError::Syntax {
                    pos: self.pos,
                    msg: "expected ',' or ']' in array",
                });
            }
        }
    }

    fn string(&mut self) -> Result<String, JsoncError> {
        let start = self.pos;
        if self.peek() != Some(b'"') {
            return Err(JsoncError::Syntax {
                pos: self.pos,
                msg: "expected '\"'",
            });
        }
        self.pos += 1;
        while let Some(b) = self.peek() {
            self.pos += 1;
            if b == b'\\' {
                if self.pos >= self.bytes.len() {
                    return Err(JsoncError::Syntax {
                        pos: start,
                        msg: "unterminated escape",
                    });
                }
                self.pos += 1;
            } else if b == b'"' {
                let raw = &self.src[start..self.pos];
                return serde_json::from_str(raw).map_err(|_| JsoncError::Syntax {
                    pos: start,
                    msg: "invalid JSON string",
                });
            }
        }
        Err(JsoncError::Syntax {
            pos: start,
            msg: "unterminated string",
        })
    }

    fn number(&mut self) -> Result<(), JsoncError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let mut digits = 0;
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.pos += 1;
                digits += 1;
            } else {
                break;
            }
        }
        if digits == 0 {
            return Err(JsoncError::Syntax {
                pos: start,
                msg: "invalid number",
            });
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        Ok(())
    }

    fn expect_bytes(&mut self, lit: &[u8]) -> Result<(), JsoncError> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(JsoncError::Syntax {
                pos: self.pos,
                msg: "unexpected token",
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_comments_hooks_and_other_env_keys() {
        let src = r#"{
  // User's personal Claude settings
  "permissions": {
    "allow": ["Bash(cargo test*)"]
  },
  /* Custom hooks must stay untouched */
  "hooks": {
    "Stop": [{ "hooks": [{ "type": "command", "command": "echo done" }] }]
  },
  "env": {
    // Keep auto-updater off
    "DISABLE_AUTOUPDATER": "1",
    "ANTHROPIC_BASE_URL": "https://old.relay"
  }
}
"#;
        let out = set_string(src, &["env", "ANTHROPIC_BASE_URL"], "https://new.relay").unwrap();
        let out = set_string(&out, &["env", "ANTHROPIC_AUTH_TOKEN"], "tok-123").unwrap();
        let out = set_string(&out, &["model"], "claude-sonnet-4-5").unwrap();

        assert!(out.contains("// User's personal Claude settings"));
        assert!(out.contains("/* Custom hooks must stay untouched */"));
        assert!(out.contains("// Keep auto-updater off"));
        assert!(out.contains(r#""DISABLE_AUTOUPDATER": "1""#));
        assert!(out.contains(r#""ANTHROPIC_BASE_URL": "https://new.relay""#));
        assert!(out.contains(r#""ANTHROPIC_AUTH_TOKEN": "tok-123""#));
        assert!(out.contains(r#""model": "claude-sonnet-4-5""#));

        // Removing the key leaves valid JSONC and keeps all comments.
        let out2 = remove_key(&out, &["env", "ANTHROPIC_AUTH_TOKEN"]).unwrap();
        assert!(!out2.contains("ANTHROPIC_AUTH_TOKEN"));
        assert!(out2.contains("// Keep auto-updater off"));
        assert!(out2.contains(r#""DISABLE_AUTOUPDATER": "1""#));
    }

    #[test]
    fn creates_nested_env_and_produces_valid_json() {
        let src = "{\n  \"theme\": \"dark\"\n}\n";
        let out = set_string(src, &["env", "ANTHROPIC_BASE_URL"], "https://relay.test").unwrap();
        let out = set_string(&out, &["env", "ANTHROPIC_AUTH_TOKEN"], "sk-abc").unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["env"]["ANTHROPIC_BASE_URL"], "https://relay.test");
        assert_eq!(v["env"]["ANTHROPIC_AUTH_TOKEN"], "sk-abc");

        let out = remove_key(&out, &["env", "ANTHROPIC_AUTH_TOKEN"]).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert!(v["env"].get("ANTHROPIC_AUTH_TOKEN").is_none());
        assert_eq!(v["env"]["ANTHROPIC_BASE_URL"], "https://relay.test");
    }

    #[test]
    fn handles_empty_file_and_single_line_object() {
        let out = set_string("", &["env", "ANTHROPIC_API_KEY"], "sk-1").unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["env"]["ANTHROPIC_API_KEY"], "sk-1");

        let out2 = set_string("{\"a\": 1}", &["b"], "two").unwrap();
        let v2: serde_json::Value = serde_json::from_str(&out2).unwrap();
        assert_eq!(v2["a"], 1);
        assert_eq!(v2["b"], "two");
    }
}
