//! The logo of the company that made a model, as opencode shows it.

use super::setup::FLAME;
use rune::{El, Icon, icon};
use rune_kit::Kit;

macro_rules! logos {
    ($($name:ident $file:literal),+ $(,)?) => {
        $(static $name: Icon = Icon::svg($file, include_str!(concat!("../../../assets/makers/", $file, ".svg")));)+
    };
}

logos! {
    ALIBABA "alibaba", COHERE "cohere", DEEPSEEK "deepseek", GOOGLE "google", META "meta", MINIMAX "minimax",
    MISTRAL "mistral", MOONSHOT "moonshotai", OPENAI "openai", XAI "xai", ZHIPU "zhipuai",
}

/// Whose logo stands for one of `opencode::FAMILIES`.
fn maker(family: &str) -> Option<&'static Icon> {
    Some(match family {
        "gemma" => &GOOGLE,
        "qwen" | "qwq" => &ALIBABA,
        "llama" => &META,
        "mistral" | "ministral" | "devstral" | "codestral" | "magistral" | "pixtral" => &MISTRAL,
        "deepseek" => &DEEPSEEK,
        "glm" => &ZHIPU,
        "kimi" => &MOONSHOT,
        "minimax" => &MINIMAX,
        "gpt" => &OPENAI,
        "grok" => &XAI,
        "command" => &COHERE,
        _ => return None,
    })
}

/// ember's own flame when the maker is not known, so that names in a list stay in line.
pub fn logo(family: Option<&str>, size: f32, k: &Kit) -> El {
    match family.and_then(maker) {
        Some(logo) => icon(logo, size).color(k.c.text_base),
        None => icon(&FLAME, size).color(k.c.text_muted),
    }
    .a11y_hidden()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_family_opencode_knows_has_a_logo() {
        for family in crate::opencode::FAMILIES {
            assert!(maker(family).is_some(), "{family}");
        }
        assert!(maker("smollm").is_none());
    }
}
