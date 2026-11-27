use clap::ValueEnum;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
}

impl Shell {
    /// Runs `eyo env diff` before every prompt and after every `cd`.
    pub fn hook(self) -> &'static str {
        match self {
            Self::Zsh => {
                r#"_eyo_env() { trap -- '' SIGINT; eval "$(command eyo env diff zsh)"; trap - SIGINT; }
typeset -ag precmd_functions chpwd_functions
(( ${precmd_functions[(I)_eyo_env]} )) || precmd_functions=(_eyo_env $precmd_functions)
(( ${chpwd_functions[(I)_eyo_env]} )) || chpwd_functions=(_eyo_env $chpwd_functions)"#
            }
            Self::Bash => {
                r#"_eyo_env() { local status=$?; trap -- '' SIGINT; eval "$(command eyo env diff bash)"; trap - SIGINT; return $status; }
[[ ";${PROMPT_COMMAND[*]:-};" == *";_eyo_env;"* ]] || PROMPT_COMMAND="_eyo_env${PROMPT_COMMAND:+;$PROMPT_COMMAND}""#
            }
            Self::Fish => {
                r#"function __eyo_env --on-event fish_prompt --on-variable PWD
    command eyo env diff fish | source
end"#
            }
        }
    }

    pub fn export(self, key: &str, value: &str) -> String {
        match self {
            Self::Fish if key.ends_with("PATH") && value.contains(':') => {
                format!("set -gx {key} (string split : -- {});", fish_quote(value))
            }
            Self::Fish => format!("set -gx {key} {};", fish_quote(value)),
            _ => format!("export {key}={};", sh_quote(value)),
        }
    }

    pub fn unset(self, key: &str) -> String {
        match self {
            Self::Fish => format!("set -e {key};"),
            _ => format!("unset {key};"),
        }
    }
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn fish_quote(s: &str) -> String {
    format!("'{}'", s.replace('\\', r"\\").replace('\'', r"\'"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes() {
        assert_eq!(Shell::Zsh.export("A", "it's"), r"export A='it'\''s';");
        assert_eq!(Shell::Fish.export("A", r"a\'b"), r"set -gx A 'a\\\'b';");
        assert_eq!(
            Shell::Fish.export("PATH", "/a:/b"),
            "set -gx PATH (string split : -- '/a:/b');"
        );
        assert_eq!(Shell::Bash.unset("A"), "unset A;");
    }
}
