//! The compiled-in languages recovery tooling can name.
use nitride_core::*;

pub fn recovery_language(profile: &str) -> Option<&'static Language<'static>> {
    Some(match profile {
        "portable" => &crate::LANGUAGE,
        "power" => &crate::power::LANGUAGE,
        "composition" => &crate::composition::LANGUAGE,
        "xml" => &crate::xml::LANGUAGE,
        "namespaces" => &crate::namespaces::LANGUAGE,
        "inference" => &crate::inference::LANGUAGE,
        "calls" => &crate::calls::LANGUAGE,
        "functions" => &crate::functions::LANGUAGE,
        "dates" => &crate::dates::LANGUAGE,
        "rewrites" => &crate::rewrites::LANGUAGE,
        "csharp4" => &crate::csharp4::LANGUAGE,
        "context" => &crate::context::LANGUAGE,
        "grammar" => &crate::grammar_fixture::LANGUAGE,
        _ => return None,
    })
}
