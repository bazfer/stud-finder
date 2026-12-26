//! The small inflection heuristics Ruby `StudFinder::RailsInference` uses.
//! These aren't Rails' rules: a wrong guess just doesn't match any file.

/// `user_role` → `UserRole`. Like Ruby's `capitalize`, this lowercases the
/// rest of each part, so `HTTPClient` becomes `Httpclient`.
pub fn camelize(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for part in segment.split('_') {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(&chars.as_str().to_lowercase());
        }
    }
    out
}

pub fn singularize(word: &str) -> String {
    let irregular = match word.to_lowercase().as_str() {
        "people" => Some("person"),
        "children" => Some("child"),
        "men" => Some("man"),
        "women" => Some("woman"),
        "mice" => Some("mouse"),
        "geese" => Some("goose"),
        _ => None,
    };
    if let Some(singular) = irregular {
        return singular.to_string();
    }
    if ["ses", "xes", "zes", "ches", "shes"]
        .iter()
        .any(|suffix| word.ends_with(suffix))
    {
        return word[..word.len() - 2].to_string();
    }
    if let Some(stem) = word.strip_suffix("ies") {
        return format!("{stem}y");
    }
    word.strip_suffix('s').unwrap_or(word).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camelizes_like_ruby_capitalize() {
        assert_eq!(camelize("user_role"), "UserRole");
        assert_eq!(camelize("HTTP_client"), "HttpClient");
        assert_eq!(camelize("_leading"), "Leading");
    }

    #[test]
    fn singularizes_with_the_ruby_heuristics() {
        for (plural, singular) in [
            ("comments", "comment"),
            ("statuses", "status"),
            ("boxes", "box"),
            ("branches", "branch"),
            ("categories", "category"),
            ("people", "person"),
            ("sheep", "sheep"),
        ] {
            assert_eq!(singularize(plural), singular);
        }
    }
}
