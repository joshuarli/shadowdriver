use std::path::Path;

use miniserde::json::{Array, Number, Object, Value};

pub(crate) fn load(path: &Path) -> Result<Value, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|error| format!("read cookies {}: {error}", path.display()))?;
    parse(path, &content)
}

fn parse(path: &Path, content: &str) -> Result<Value, String> {
    let trimmed = content.trim_start();
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        let value = miniserde::json::from_str::<Value>(content)
            .map_err(|error| format!("parse cookies {} as JSON: {error}", path.display()))?;
        return normalize_json(path, value);
    }
    Ok(Value::Array(parse_netscape(content)))
}

fn normalize_json(path: &Path, value: Value) -> Result<Value, String> {
    let cookies = match value {
        Value::Array(cookies) => cookies,
        Value::Object(mut object) => match object.remove("cookies") {
            Some(Value::Array(cookies)) => cookies,
            _ => return Err(format!("cookies {}: JSON must be an array", path.display())),
        },
        _ => return Err(format!("cookies {}: JSON must be an array", path.display())),
    };

    let mut normalized = Array::new();
    for (index, cookie) in cookies.into_iter().enumerate() {
        normalized.push(normalize_cookie(path, index, cookie)?);
    }
    Ok(Value::Array(normalized))
}

fn normalize_cookie(path: &Path, index: usize, value: Value) -> Result<Value, String> {
    let Value::Object(mut object) = value else {
        return Err(format!(
            "cookies {}: cookie {index} must be an object",
            path.display()
        ));
    };
    if !matches!(object.get("name"), Some(Value::String(_)))
        || !matches!(object.get("value"), Some(Value::String(_)))
    {
        return Err(format!(
            "cookies {}: cookie {index} needs string name and value",
            path.display()
        ));
    }
    if !object.contains_key("expires")
        && let Some(expiration) = object.remove("expirationDate")
    {
        object.insert("expires".into(), expiration);
    }
    if let Some(Value::String(same_site)) = object.get_mut("sameSite") {
        match same_site.as_str() {
            "no_restriction" => *same_site = "None".into(),
            "lax" => *same_site = "Lax".into(),
            "strict" => *same_site = "Strict".into(),
            "unspecified" => {
                object.remove("sameSite");
            }
            _ => {}
        }
    }
    for field in ["expirationDate", "hostOnly", "session", "storeId"] {
        object.remove(field);
    }
    Ok(Value::Object(object))
}

fn parse_netscape(content: &str) -> Array {
    let mut cookies = Array::new();
    for line in content.lines() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let (http_only, line) = match line.strip_prefix("#HttpOnly_") {
            Some(line) => (true, line),
            None if line.starts_with('#') => continue,
            None => (false, line),
        };
        let fields = line.split('\t').collect::<Vec<_>>();
        if fields.len() != 7 {
            continue;
        }
        let mut cookie = Object::new();
        cookie.insert("domain".into(), string(fields[0]));
        cookie.insert("path".into(), string(fields[2]));
        cookie.insert("secure".into(), Value::Bool(fields[3] == "TRUE"));
        if let Ok(expires) = fields[4].parse::<u64>()
            && expires > 0
        {
            cookie.insert("expires".into(), Value::Number(Number::U64(expires)));
        }
        cookie.insert("name".into(), string(fields[5]));
        cookie.insert("value".into(), string(fields[6]));
        cookie.insert("httpOnly".into(), Value::Bool(http_only));
        cookies.push(Value::Object(cookie));
    }
    cookies
}

fn string(value: &str) -> Value {
    Value::String(value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_netscape_cookie_files() {
        let value = parse(
            Path::new("cookies.txt"),
            "#HttpOnly_.example.com\tTRUE\t/\tTRUE\t1700000000\tsession\tsecret\n",
        )
        .unwrap();
        let Value::Array(cookies) = value else {
            panic!("expected cookie array");
        };
        assert_eq!(cookies.len(), 1);
        assert!(matches!(cookies[0], Value::Object(_)));
    }

    #[test]
    fn loads_multi_host_export_from_export_cookies() {
        let value = parse(
            Path::new("cookies.txt"),
            "# Netscape HTTP Cookie File\n\
             .accounts.example.com\tTRUE\t/\tTRUE\t0\taccount\tsecret\n\
             example.test\tTRUE\t/\tFALSE\t1700000000\tvisitor\tknown\n",
        )
        .unwrap();
        let Value::Array(cookies) = value else {
            panic!("expected cookie array");
        };
        assert_eq!(cookies.len(), 2);
        assert!(matches!(
            &cookies[0],
            Value::Object(cookie)
                if matches!(cookie.get("domain"), Some(Value::String(value)) if value == ".accounts.example.com")
                    && matches!(cookie.get("name"), Some(Value::String(value)) if value == "account")
        ));
        assert!(matches!(
            &cookies[1],
            Value::Object(cookie)
                if matches!(cookie.get("domain"), Some(Value::String(value)) if value == "example.test")
                    && matches!(cookie.get("name"), Some(Value::String(value)) if value == "visitor")
        ));
    }

    #[test]
    fn normalizes_browser_json_cookie_exports() {
        let value = parse(
            Path::new("cookies.json"),
            r#"{"cookies":[{"name":"session","value":"secret","expirationDate":1700000000,"sameSite":"no_restriction","hostOnly":true}]}"#,
        )
        .unwrap();
        let Value::Array(cookies) = value else {
            panic!("expected cookie array");
        };
        let Value::Object(cookie) = &cookies[0] else {
            panic!("expected cookie object");
        };
        assert!(cookie.contains_key("expires"));
        assert!(matches!(
            cookie.get("sameSite"),
            Some(Value::String(value)) if value == "None"
        ));
        assert!(!cookie.contains_key("hostOnly"));
    }
}
