//! Testes unitários do binário `loi`.
//!
//! Ficam em arquivo próprio, separados do código de produção.

use super::{decode_stamp_path, encode_stamp_path, parse_tool};
use std::path::Path;

fn parts(value: &str) -> Option<(String, Vec<String>)> {
    parse_tool(value).map(|tool| {
        (
            tool.program.to_string_lossy().into_owned(),
            tool.args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
        )
    })
}

#[test]
fn tool_value_without_arguments() {
    assert_eq!(parts("cc"), Some(("cc".to_string(), vec![])));
}

#[test]
fn tool_value_splits_whitespace_arguments() {
    assert_eq!(
        parts("ccache  cc\t-O2"),
        Some((
            "ccache".to_string(),
            vec!["cc".to_string(), "-O2".to_string()]
        ))
    );
}

#[test]
fn tool_value_honours_quotes_and_escapes() {
    assert_eq!(
        parts(r#""/opt/my cc/bin/cc" -D'NAME=a b' -I/some\ path"#),
        Some((
            "/opt/my cc/bin/cc".to_string(),
            vec!["-DNAME=a b".to_string(), "-I/some path".to_string(),]
        ))
    );
    assert_eq!(
        parts(r#""cc" -DNAME="a b""#),
        Some(("cc".to_string(), vec!["-DNAME=a b".to_string()]))
    );
}

#[test]
fn empty_tool_value_is_rejected() {
    assert_eq!(parts(""), None);
    assert_eq!(parts("   \t "), None);
    assert_eq!(parts("''"), None);
}

#[test]
fn stamp_paths_round_trip_through_encoding() {
    for path in [
        "generated.c",
        "with space/generated.c",
        "percent%name.c",
        "line\nbreak.c",
        "carriage\rreturn.c",
        "unicode-ção.c",
    ] {
        let encoded = encode_stamp_path(Path::new(path));
        assert!(!encoded.contains('\n'), "{encoded}");
        assert!(!encoded.contains('\r'), "{encoded}");
        assert_eq!(
            decode_stamp_path(&encoded).as_deref(),
            Some(Path::new(path)),
            "round trip failed for {path:?}"
        );
    }
}

#[test]
fn stamp_path_decoding_rejects_unknown_escapes() {
    assert_eq!(decode_stamp_path("%0B"), None);
    assert_eq!(decode_stamp_path("%2"), None);
}
