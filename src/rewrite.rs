use regex::Regex;
use url::Url;

pub fn should_rewrite_body(content_type: &str) -> bool {
    content_type.contains("text/html")
    || content_type.contains("text/css")
    || content_type.contains("application/javascript")
    || content_type.contains("text/javascript")
    || content_type.contains("application/json")
    || content_type.contains("text/plain")
    || content_type.contains("application/xml")
}

pub fn rewrite_body(body: &str, public_base: &str, backend: &str) -> String {
    let mut result = body.to_string();
    result = result.replace(backend, public_base);
    result = result.replace(&format!("{}/", backend), &format!("{}/", public_base));
    let re_attr = Regex::new(
        r#"(?ix)
    (?P<prefix>
    \b(?:href|src|action|poster|srcset|data-[a-z0-9_-]+|content)
    \s*=\s*
    ["']
    )
    (?P<path>/[^"']*)
    (?P<suffix>["'])
    "#,
    )
    .unwrap();
    result = re_attr
    .replace_all(&result, |caps: &regex::Captures| {
        let prefix = &caps["prefix"];
        let path = &caps["path"];
        let suffix = &caps["suffix"];

        if path.starts_with("//") || already_rewritten(path, public_base) {
            format!("{}{}{}", prefix, path, suffix)
        } else {
            let new_path = join(public_base, path);
            format!("{}{}{}", prefix, new_path, suffix)
        }
    })
    .into_owned();
    let re_css = Regex::new(
        r#"(?i)(?P<prefix>(?:url\s*\(\s*["']?|@import\s+["']?))/(?P<path>[^"')\s]*)"#,
    )
    .unwrap();
    result = re_css
    .replace_all(&result, |caps: &regex::Captures| {
        let prefix = &caps["prefix"];
        let path = &caps["path"];
        if path.starts_with("//") || already_rewritten(path, public_base) {
            format!("{}/{}", prefix, path)
        } else {
            format!("{}{}", prefix, join(public_base, &format!("/{}", path)))
        }
    })
    .into_owned();
    let re_json = Regex::new(r#"(?P<quote>["'])/(?P<path>[a-zA-Z0-9_/.+-]*)"#).unwrap();
    result = re_json
    .replace_all(&result, |caps: &regex::Captures| {
        let quote = &caps["quote"];
        let path = &caps["path"];
        if path.is_empty() || already_rewritten(path, public_base) {
            format!("{}/{}", quote, path)
        } else {
            format!("{}{}", quote, join(public_base, &format!("/{}", path)))
        }
    })
    .into_owned();
    result
}

fn join(base: &str, path: &str) -> String {
    let path = path.trim_start_matches('/');
    if path.is_empty() {
        base.to_string()
    } else {
        format!("{}/{}", base.trim_end_matches('/'), path)
    }
}

fn already_rewritten(path: &str, public_base: &str) -> bool {
    if let Ok(url) = Url::parse(public_base) {
        let base_path = url.path(); // z.B. "/games"
        if base_path.is_empty() || base_path == "/" {
            return false;
        }
        path == base_path
        || path.starts_with(&format!("{}/", base_path))
        || path == base_path.trim_start_matches('/')
        || path.starts_with(&format!("{}/", base_path.trim_start_matches('/')))
    } else {
        let clean = public_base.trim_start_matches('/');
        if clean.is_empty() {
            return false;
        }
        path == clean
        || path == format!("/{}", clean)
        || path.starts_with(&format!("{}/", clean))
        || path.starts_with(&format!("/{}/", clean))
    }
}
