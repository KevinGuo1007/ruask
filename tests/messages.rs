//! ruask 自己的提示与报错按语言显示：-L → 文件 language → locale → 英文；退出码与语言无关。

mod support;

use std::fs;
use std::process::{Command, Output, Stdio};

use mockito::Server;
use support::{openai_stream, request_query};

fn bare(home: &std::path::Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ruask"));
    command.env_clear().env("HOME", home).stdin(Stdio::null());
    command
}

fn has_chinese(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c as u32, 0x3000..=0x303F | 0x3400..=0x9FFF | 0xFF00..=0xFFEF))
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn message_language_follows_option_then_file_then_locale_then_english() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".config/ruask/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    for (option, saved, locale, chinese) in [
        (None, None, None, false),
        (None, None, Some("en_US.UTF-8"), false),
        (None, None, Some("de_DE.UTF-8"), false),
        (None, None, Some("zh_CN.UTF-8"), true),
        (None, Some("en"), Some("zh_CN.UTF-8"), false),
        (None, Some("zh"), Some("en_US.UTF-8"), true),
        (Some("en"), Some("zh"), Some("zh_CN.UTF-8"), false),
        (Some("zh"), Some("en"), Some("en_US.UTF-8"), true),
    ] {
        match saved {
            Some(language) => fs::write(&config, format!("language = \"{language}\"\n")).unwrap(),
            None => fs::write(&config, "").unwrap(),
        }
        // 参数错误发生在解析途中，也要按所选语言显示；-L 写在出错的选项之后同样有效。
        for tail in [vec!["--bogus"], vec!["-h"], vec!["--version"], vec!["git"]] {
            let mut command = bare(home.path());
            if let Some(locale) = locale {
                command.env("LANG", locale);
            }
            command.args(&tail);
            if let Some(language) = option {
                command.args(["-L", language]);
            }
            let output = command.output().unwrap();
            assert_eq!(
                has_chinese(&text(&output)),
                chinese,
                "{option:?} {saved:?} {locale:?} {tail:?}: {output:?}"
            );
        }
    }
}

#[test]
fn a_language_option_after_the_separator_belongs_to_the_target_command() {
    let home = tempfile::tempdir().unwrap();
    let output = bare(home.path())
        .args(["--", "curl", "-L", "zh"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert!(!has_chinese(&text(&output)), "{output:?}");
}

#[test]
fn exit_codes_do_not_depend_on_the_message_language() {
    let home = tempfile::tempdir().unwrap();
    let truncated = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"> Partial\\n\"},\"finish_reason\":null}]}\n\n";
    let unsupported = r#"{"error":{"code":"streaming_not_supported"}}"#;
    for (status, body, code) in [
        (200, openai_stream("- List:\n`ls`"), 0),
        (401, "{}".into(), 4),
        (429, "{}".into(), 4),
        (500, "{}".into(), 4),
        // 流式和回退请求都被拒绝。
        (400, unsupported.into(), 4),
        (200, truncated.into(), 5),
        (200, openai_stream(""), 5),
        (200, "{\"choices\":[]}".into(), 5),
        (200, "{broken".into(), 5),
        // 显示部分回答后，流内才报告不支持流式：不再回退。
        (200, format!("{truncated}data: {unsupported}\n\n"), 5),
    ] {
        let mut server = Server::new();
        let _mock = server
            .mock("POST", "/v1/chat/completions")
            .match_request(|request| request_query(request)["command_query"] == "ls")
            .with_status(status)
            .with_header("content-type", "text/event-stream")
            .with_body(&body)
            .create();
        for (language, chinese) in [("en", false), ("zh", true)] {
            let output = bare(home.path())
                .env("OPENAI_BASE_URL", format!("{}/v1", server.url()))
                .env("OPENAI_API_KEY", "test-key")
                .env("OPENAI_MODEL", "test-model")
                .args(["-L", language, "ls"])
                .output()
                .unwrap();
            assert_eq!(
                output.status.code(),
                Some(code),
                "{language} {body}: {output:?}"
            );
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(stderr.is_empty(), code == 0, "{output:?}");
            assert_eq!(has_chinese(&stderr), chinese && code != 0, "{output:?}");
        }
    }
}

#[test]
fn the_configuration_template_is_commented_in_the_message_language() {
    for (locale, chinese) in [("en_US.UTF-8", false), ("zh_CN.UTF-8", true)] {
        let home = tempfile::tempdir().unwrap();
        let output = bare(home.path())
            .env("LANG", locale)
            .arg("--init-config")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(has_chinese(&text(&output)), chinese, "{output:?}");
        let template = fs::read_to_string(home.path().join(".config/ruask/config.toml")).unwrap();
        assert_eq!(has_chinese(&template), chinese, "{template}");
        let parsed: toml::Value = toml::from_str(&template).unwrap();
        for protocol in ["openai", "anthropic"] {
            for field in ["base_url", "model", "api_key"] {
                assert!(parsed[protocol][field].is_str(), "{template}");
            }
        }
        // 注释掉的可选项取消注释后仍是有效配置。
        let enabled: toml::Value = toml::from_str(
            &template
                .replace("# language", "language")
                .replace("# thinking", "thinking"),
        )
        .unwrap();
        assert!(enabled["language"].is_str() && enabled["openai"]["thinking"].is_str());
    }
}
