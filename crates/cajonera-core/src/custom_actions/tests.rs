use super::*;
use std::path::PathBuf;

fn item(path: &str, is_dir: bool, mime: Option<&str>) -> ActionItem {
    ActionItem {
        path: PathBuf::from(path),
        is_dir,
        mime: mime.map(str::to_owned),
    }
}

fn make_executable(dir: &Path, name: &str) {
    let path = dir.join(name);
    std::fs::write(&path, b"#!/bin/sh\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

#[test]
fn parses_full_nemo_action_and_roundtrips() {
    let raw = r#"
# Sample action
[Nemo Action]
Name=Convert %f to PNG
Exec=magick %F "%P/%e.png"
Selection=s
Extensions=jpg;jpeg;.WEBP;
Mimetypes=image/*;
Dependencies=magick;!broken-tool;
Terminal=true
Group=Images
Icon=image
Active=true
"#;
    let a = parse_action_str(
        raw,
        "convert.nemo_action".into(),
        PathBuf::from("convert.nemo_action"),
    );
    assert!(a.issues.is_empty(), "unexpected issues: {:?}", a.issues);
    assert_eq!(a.name, "Convert %f to PNG");
    assert_eq!(a.exec, r#"magick %F "%P/%e.png""#);
    assert_eq!(a.selection, SelectionRule::Single);
    assert_eq!(
        a.extensions,
        vec![
            ExtensionToken::Ext("jpg".into()),
            ExtensionToken::Ext("jpeg".into()),
            ExtensionToken::Ext("webp".into()),
        ]
    );
    assert_eq!(a.mimetypes, vec!["image/*"]);
    assert_eq!(
        a.dependencies,
        vec![
            Dependency {
                target: "magick".into(),
                negated: false,
            },
            Dependency {
                target: "broken-tool".into(),
                negated: true,
            },
        ]
    );
    assert!(a.terminal);
    assert_eq!(a.group.as_deref(), Some("Images"));
    assert_eq!(a.icon.as_deref(), Some("image"));
    assert!(a.active);

    let serialized = serialize_action(&a);
    let reparsed = parse_action_str(&serialized, a.id.clone(), a.path.clone());
    assert_eq!(reparsed, a);
}

#[test]
fn parser_reports_syntax_and_missing_required_keys() {
    let bad = "[Nemo Action]\nSelection=bogus\nTerminal=maybe\nActive=nope\nBrokenLine\n";
    let action = parse_action_str(bad, "bad.action".into(), PathBuf::new());
    assert!(!action.is_valid());
    let invalid = |line, key, value: &str| ActionIssue {
        line: Some(line),
        kind: IssueKind::InvalidValue {
            key,
            value: value.into(),
        },
    };
    assert_eq!(
        action.validate(),
        [
            invalid(2, "Selection", "bogus"),
            invalid(3, "Terminal", "maybe"),
            invalid(4, "Active", "nope"),
            ActionIssue {
                line: Some(5),
                kind: IssueKind::InvalidLine("BrokenLine".into()),
            },
            ActionIssue {
                line: None,
                kind: IssueKind::MissingName,
            },
            ActionIssue {
                line: None,
                kind: IssueKind::Exec(ExecError::Empty),
            },
        ]
    );

    let unclosed = "\u{feff}[Action]\r\nName=Oops\r\nExec=echo 'unclosed\r\n";
    let action = parse_action_str(unclosed, "unclosed.action".into(), PathBuf::new());
    assert_eq!(action.name, "Oops");
    assert_eq!(
        action.validate(),
        [ActionIssue {
            line: None,
            kind: IssueKind::Exec(ExecError::UnclosedQuote),
        }]
    );
}

#[test]
fn updating_a_file_keeps_what_cajonera_does_not_manage() {
    let original = "# Mine\r\n[Nemo Action]\r\nName=Old\r\nName[es]=Viejo\r\nComment=Hi\r\nExec=echo %F\r\nSelection=notnone\r\nGroup=Tools\r\nTerminal=maybe\r\n\r\n[Other]\r\nName=Keep\r\n";
    let mut action = parse_action_str(original, "x.nemo_action".into(), PathBuf::new());

    action.active = false;
    assert_eq!(
        update_action_text(original, &action, false),
        original.replace("maybe\r\n", "maybe\r\nActive=false\r\n")
    );

    action.active = true;
    action.name = "New\nExec=evil".into();
    action.group = None;
    action.terminal = true;
    assert_eq!(
        update_action_text(original, &action, true),
        original
            .replace("Name=Old", "Name=New Exec=evil")
            .replace("Group=Tools\r\n", "")
            .replace("maybe", "true")
    );

    // A file without the section gets one.
    let action = CustomAction {
        name: "A".into(),
        exec: "b".into(),
        ..CustomAction::new_draft()
    };
    let text = update_action_text("[Desktop Entry]\nName=X\n", &action, true);
    assert!(text.starts_with("[Desktop Entry]\nName=X\n[Nemo Action]\nName=A\n"));
    assert!(parse_action_str(&text, String::new(), PathBuf::new()).is_valid());
}

#[test]
fn selection_rules_match_expected_counts() {
    assert_eq!(parser::parse_selection("s"), Some(SelectionRule::Single));
    assert_eq!(
        parser::parse_selection("single"),
        Some(SelectionRule::Single)
    );
    assert_eq!(parser::parse_selection("m"), Some(SelectionRule::Multiple));
    assert_eq!(
        parser::parse_selection("multiple"),
        Some(SelectionRule::Multiple)
    );
    assert_eq!(parser::parse_selection("any"), Some(SelectionRule::Any));
    assert_eq!(parser::parse_selection("notnone"), Some(SelectionRule::Any));
    assert_eq!(parser::parse_selection("none"), Some(SelectionRule::None));
    assert_eq!(parser::parse_selection("3"), Some(SelectionRule::Exact(3)));
    assert_eq!(parser::parse_selection("0"), Some(SelectionRule::None));

    assert!(matches_selection(SelectionRule::Single, 1));
    assert!(!matches_selection(SelectionRule::Single, 0));
    assert!(!matches_selection(SelectionRule::Single, 2));

    assert!(matches_selection(SelectionRule::Multiple, 2));
    assert!(matches_selection(SelectionRule::Multiple, 5));
    assert!(!matches_selection(SelectionRule::Multiple, 1));

    assert!(matches_selection(SelectionRule::Any, 1));
    assert!(matches_selection(SelectionRule::Any, 4));
    assert!(!matches_selection(SelectionRule::Any, 0));

    assert!(matches_selection(SelectionRule::None, 0));
    assert!(!matches_selection(SelectionRule::None, 1));

    assert!(matches_selection(SelectionRule::Exact(2), 2));
    assert!(!matches_selection(SelectionRule::Exact(2), 1));
}

#[test]
fn extension_and_mimetype_matching_cover_all_special_tokens() {
    let png = item("/tmp/photo.PNG", false, Some("image/png"));
    let jpg = item("/tmp/pic.jpg", false, Some("image/jpeg"));
    let no_ext = item("/tmp/Makefile", false, Some("text/plain"));
    let folder = item("/tmp/docs", true, None);

    assert!(matches_extensions(
        &parser::parse_extensions("dir"),
        std::slice::from_ref(&folder)
    ));
    assert!(!matches_extensions(
        &parser::parse_extensions("dir"),
        std::slice::from_ref(&png)
    ));

    assert!(matches_extensions(
        &parser::parse_extensions("nodirs"),
        &[png.clone(), no_ext.clone()]
    ));
    assert!(!matches_extensions(
        &parser::parse_extensions("nodirs"),
        &[png.clone(), folder.clone()]
    ));

    assert!(matches_extensions(
        &parser::parse_extensions("none"),
        std::slice::from_ref(&no_ext)
    ));
    assert!(!matches_extensions(
        &parser::parse_extensions("none"),
        std::slice::from_ref(&png)
    ));
    assert!(!matches_extensions(
        &parser::parse_extensions("none"),
        std::slice::from_ref(&folder)
    ));

    assert!(matches_extensions(
        &parser::parse_extensions("any"),
        &[png.clone(), folder.clone()]
    ));
    assert!(matches_extensions(
        &parser::parse_extensions("png;jpg"),
        &[png.clone(), jpg.clone()]
    ));
    assert!(!matches_extensions(
        &parser::parse_extensions("png;jpg"),
        &[png.clone(), no_ext.clone()]
    ));
    let archive = item("/tmp/Backup.TAR.gz", false, None);
    assert!(matches_extensions(
        &parser::parse_extensions("tar.gz"),
        std::slice::from_ref(&archive)
    ));
    assert!(!matches_extensions(
        &parser::parse_extensions("ar.gz;.backup"),
        std::slice::from_ref(&archive)
    ));
    assert!(matches_extensions(
        &parser::parse_extensions("nodirs;png"),
        std::slice::from_ref(&png)
    ));
    assert!(!matches_extensions(
        &parser::parse_extensions("nodirs;png"),
        std::slice::from_ref(&jpg)
    ));

    assert!(matches_mimetypes(
        &["image/*".into()],
        &[png.clone(), jpg.clone()]
    ));
    assert!(!matches_mimetypes(
        &["image/*".into()],
        &[png.clone(), no_ext.clone()]
    ));
    assert!(matches_mimetypes(
        &["inode/directory".into()],
        std::slice::from_ref(&folder)
    ));
    assert!(matches_mimetypes(&["*/*".into()], &[png, folder]));
}

#[test]
fn dependencies_check_binaries_paths_and_negations() {
    let dir = tempfile::tempdir().unwrap();
    make_executable(dir.path(), "mytool");
    let present_file = dir.path().join("marker.txt");
    std::fs::write(&present_file, b"ok").unwrap();
    let missing_file = dir.path().join("nope.txt");
    let path_env = std::env::join_paths([dir.path()])
        .unwrap()
        .to_string_lossy()
        .into_owned();

    let deps = parser::parse_dependencies(&format!(
        "mytool;!missing_tool;{};!{}",
        present_file.display(),
        missing_file.display()
    ));
    assert!(check_dependencies_with_path(&deps, &path_env));

    let failing_missing = parser::parse_dependencies("mytool;missing_tool");
    assert!(!check_dependencies_with_path(&failing_missing, &path_env));

    let failing_negated = parser::parse_dependencies("!mytool");
    assert!(!check_dependencies_with_path(&failing_negated, &path_env));
}

#[test]
fn direct_exec_expands_placeholders_safely_without_shell_injection() {
    let ctx = ActionContext {
        current_dir: PathBuf::from("/tmp/my folder"),
        selection: vec![
            item(
                "/tmp/my folder/a b; rm -rf ~; $(whoami).png",
                false,
                Some("image/png"),
            ),
            item(
                "/tmp/my folder/it's `bad` $HOME.png",
                false,
                Some("image/png"),
            ),
        ],
    };

    let cmd = expand_exec(
        "viewer --dir=%P --name=%p --first=%f --stem=%e --pct=100%% %F",
        &ctx,
    )
    .unwrap();
    assert!(!cmd.uses_explicit_shell());
    assert_eq!(cmd.program, "viewer");
    assert_eq!(
        cmd.args,
        vec![
            "--dir=/tmp/my folder",
            "--name=my folder",
            "--first=a b; rm -rf ~; $(whoami).png",
            "--stem=a b; rm -rf ~; $(whoami)",
            "--pct=100%",
            "/tmp/my folder/a b; rm -rf ~; $(whoami).png",
            "/tmp/my folder/it's `bad` $HOME.png",
        ]
    );

    let name = expand_name("Process %f in %p (100%%)", &ctx);
    assert_eq!(
        name,
        "Process a b; rm -rf ~; $(whoami).png in my folder (100%)"
    );
}

#[test]
fn uri_placeholder_percent_encodes_paths() {
    let ctx = ActionContext {
        current_dir: PathBuf::from("/tmp/my dir"),
        selection: vec![item("/tmp/my dir/hello world #1.txt", false, None)],
    };
    let cmd = expand_exec("open-uris %U", &ctx).unwrap();
    assert_eq!(
        cmd.args,
        vec!["file:///tmp/my%20dir/hello%20world%20%231.txt"]
    );
}

/// A context whose only file name tries to break out of any quoting.
fn hostile(name: &str) -> ActionContext {
    let dir = if cfg!(windows) {
        r"C:\my dir"
    } else {
        "/tmp/my dir"
    };
    ActionContext {
        current_dir: PathBuf::from(dir),
        selection: vec![item(name, false, None)],
    }
}

fn tokens(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

/// Expand one shell script the way `Exec=` would.
fn script(words: &[&str], ctx: &ActionContext) -> Result<String, ExecError> {
    let command = exec::expand_tokens(&tokens(words), ctx)?;
    assert!(command.uses_explicit_shell(), "{command:?}");
    Ok(command.args.last().unwrap().clone())
}

#[test]
fn posix_scripts_receive_names_in_variables() {
    let ctx = ActionContext {
        current_dir: PathBuf::from("/tmp/my dir"),
        selection: vec![
            item("/tmp/my dir/a; $(evil).txt", false, None),
            item("/tmp/my dir/it's bad.txt", false, None),
        ],
    };
    assert_eq!(
        script(
            &[
                "sh",
                "-c",
                r#"for f in %F; do echo "$f"; done; echo "%f" '%f' 100%%"#
            ],
            &ctx
        )
        .unwrap(),
        r#"cajonera_1='/tmp/my dir/a; $(evil).txt'
cajonera_2='/tmp/my dir/it'\''s bad.txt'
cajonera_3='a; $(evil).txt'
for f in "$cajonera_1" "$cajonera_2"; do echo "$f"; done; echo "${cajonera_3}" ''"$cajonera_3"'' 100%"#
    );
    // A substitution opens a new level of quotes, and comments have none.
    let ctx = hostile("x");
    assert_eq!(
        script(
            &[
                "env",
                "bash",
                "-eo",
                "pipefail",
                "-c",
                "\"$(basename \"%f\")\" # it's\n%f"
            ],
            &ctx
        )
        .unwrap(),
        "cajonera_1=x\n\"$(basename \"${cajonera_1}\")\" # it's\n\"$cajonera_1\""
    );
    // fish escapes and expands in its own way.
    let ctx = hostile(r"a\'; evil");
    assert_eq!(
        script(&["fish", "-c", r#"echo %f "x%f""#], &ctx).unwrap_or_default(),
        if cfg!(windows) {
            // The backslash is a separator there.
            "set cajonera_1 '\\'; evil'\necho \"$cajonera_1\" \"x\"\"$cajonera_1\"\"\"".to_owned()
        } else {
            "set cajonera_1 'a\\\\\\'; evil'\necho \"$cajonera_1\" \"x\"\"$cajonera_1\"\"\""
                .to_owned()
        }
    );
}

#[test]
fn arguments_of_a_script_stay_arguments() {
    let ctx = hostile("a; b");
    for words in [
        &["sh", "tool.sh", "-c", "%f"][..],
        &["sh", "-c", "echo \"$1\"", "_", "%f"],
        &["pwsh", "-File", "tool.ps1", "%f"],
        &["wsl", "-e", "ls", "%f"],
    ] {
        let command = exec::expand_tokens(&tokens(words), &ctx).unwrap();
        assert_eq!(command.args.last().unwrap(), "a; b", "{words:?}");
    }
}

#[test]
fn powershell_scripts_receive_names_in_variables() {
    let ctx = hostile("it\u{2019}s; evil 'x'.txt");
    assert_eq!(
        script(
            &[
                "powershell",
                "-NoProfile",
                "-Comm",
                "Get-Item",
                "%f",
                "\"a%f\""
            ],
            &ctx
        )
        .unwrap(),
        "$cajonera_1 = 'it\u{2019}\u{2019}s; evil ''x''.txt'\nGet-Item ${cajonera_1} \"a${cajonera_1}\""
    );
    // Variables are only read inside double quotes.
    let ctx = hostile("a; b");
    assert_eq!(
        script(&["pwsh", "-c", "x '%f' 'it''s $5 \"%f\"' 'as $is'"], &ctx).unwrap(),
        "$cajonera_1 = 'a; b'\nx \"${cajonera_1}\" \"it's `$5 `\"${cajonera_1}`\"\" 'as $is'"
    );
    assert_eq!(
        script(&["pwsh", "-c", "x '%f"], &ctx),
        Err(ExecError::UnclosedQuote)
    );
}

#[test]
fn cmd_scripts_quote_names_and_refuse_what_quotes_do_not_protect() {
    let ctx = hostile("a & calc ^ b.txt");
    assert_eq!(
        script(&["cmd", "/D", "/C", r#"type %f & type "%f""#], &ctx).unwrap(),
        r#"type "a & calc ^ b.txt" & type "a & calc ^ b.txt""#
    );
    assert_eq!(
        script(&["cmd.exe", "/d/c", "type", "%f"], &ctx).unwrap(),
        r#"type "a & calc ^ b.txt""#
    );
    assert_eq!(
        script(&["cmd", "/C", "type %f"], &hostile("%PATH%.txt")).unwrap(),
        r#"type "%cajonera_percent%PATH%cajonera_percent%.txt""#
    );
    // Next to a variable of the script, `cmd` could pair the wrong ones.
    assert_eq!(
        script(&["cmd", "/C", "copy %f %TEMP%"], &hostile("%PATH%.txt")),
        Err(ExecError::UnsafeForCmd("%PATH%.txt".into()))
    );
    assert!(script(&["cmd", "/C", "copy %f %TEMP%"], &ctx).is_ok());
}

#[test]
fn shells_that_would_read_a_name_as_code_are_refused() {
    let ctx = hostile("a; b");
    for words in [
        &["cmd", "type", "%f"][..],
        &["start", "cmd", "/C", "type %f"],
        &["powershell", "Get-Item", "%f"],
        &["wsl", "ls", "%f"],
        &["fish", "--command=echo %f"],
    ] {
        let result = exec::expand_tokens(&tokens(words), &ctx);
        assert!(
            matches!(result, Err(ExecError::UnsafeShell(_))),
            "{words:?}"
        );
        // Without names they are fine.
        let plain: Vec<_> = words.iter().map(|w| w.replace("%f", "x")).collect();
        assert!(exec::expand_tokens(&plain, &ctx).is_ok(), "{words:?}");
    }
}

#[test]
fn names_never_enter_the_code_of_an_interpreter() {
    let ctx = hostile("a; b");
    for words in [
        &["python3.13", "-c", "print('%f')"][..],
        &["python", "-W", "ignore", "-Ic", "%f"],
        &["env", "perl", "-MFile::Copy", "-ne", "print '%F'"],
        &["node", "--eval=x('%f')"],
        &["node", "--require", "fs", "-p", "'%f'"],
        &["ruby", "-e", "1", "-e", "'%f'"],
    ] {
        let result = exec::expand_tokens(&tokens(words), &ctx);
        assert!(
            matches!(result, Err(ExecError::InterpreterCode(_))),
            "{words:?}"
        );
    }
    for words in [
        &["python", "-c", "import sys; print(sys.argv)", "%f"][..],
        &["python", "tool.py", "-c", "%f"],
        &["perl", "-e", "print @ARGV", "%f"],
        &["node", "tool.js", "--eval", "%f"],
    ] {
        let command = exec::expand_tokens(&tokens(words), &ctx).unwrap();
        assert_eq!(command.args.last().unwrap(), "a; b", "{words:?}");
    }
}

#[test]
fn angle_brackets_run_a_program_next_to_the_action() {
    let dir = tempfile::tempdir().unwrap();
    // The folder is not a template.
    let dir = dir.path().join("100%f");
    let action = CustomAction {
        name: "Script".into(),
        exec: "<tools/run.sh %f>".into(),
        path: dir.join("run.nemo_action"),
        ..CustomAction::new_draft()
    };
    let command = expand_action(&action, &hostile("a; b")).unwrap();
    assert_eq!(Path::new(&command.program), dir.join("tools/run.sh"));
    assert_eq!(command.args, ["a; b"]);
    assert!(action.is_valid());
}

/// The command reaches the program through the `sh` a terminal starts.
#[cfg(unix)]
#[test]
fn hostile_names_survive_a_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("it's $(touch pwned)");
    std::fs::create_dir(&work).unwrap();
    let term = dir.path().join("term");
    make_executable(dir.path(), "term");
    std::fs::write(&term, "#!/bin/sh\n[ \"$1\" = -e ] && shift\nexec \"$@\"\n").unwrap();
    let file = work.join("a & $(touch pwned) \" ; it's.txt");
    std::fs::write(&file, b"x").unwrap();
    let ctx = ActionContext {
        current_dir: work.clone(),
        selection: vec![ActionItem {
            path: file,
            is_dir: false,
            mime: None,
        }],
    };
    let term = term.to_string_lossy();
    for (idx, exec) in ["cp %F out0", "sh -c 'cp \"%P/%f\" out1'"]
        .iter()
        .enumerate()
    {
        let action = CustomAction {
            name: "Copy".into(),
            exec: (*exec).to_owned(),
            terminal: true,
            ..CustomAction::new_draft()
        };
        assert_eq!(
            run_action(&action, &ctx, Some(&term)),
            ExecutionOutcome::LaunchedInTerminal
        );
        assert!(appears(&work.join(format!("out{idx}"))), "{exec}");
    }
    assert_eq!(std::fs::read_dir(&work).unwrap().count(), 3);
}

/// Opens real windows, so it only runs when asked for.
#[cfg(windows)]
#[test]
#[ignore = "opens terminal windows"]
fn windows_terminals_run_the_command() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("it's ; here");
    std::fs::create_dir(&work).unwrap();
    let file = work.join("a & echo x ; it's.txt");
    std::fs::write(&file, b"x").unwrap();
    let ctx = ActionContext {
        current_dir: work.clone(),
        selection: vec![ActionItem {
            path: file,
            is_dir: false,
            mime: None,
        }],
    };
    let tar = r"C:\Windows\System32\tar.exe";
    for (name, terminal, exec) in [
        ("wt", "wt", format!("{tar} -cf wt.tar %f")),
        ("own", "cmd", format!("{tar} -cf own.tar %f")),
        ("cmd", "wt", "cmd /C 'copy %f cmd.tar'".to_owned()),
    ] {
        let action = CustomAction {
            name: name.into(),
            exec,
            terminal: true,
            ..CustomAction::new_draft()
        };
        let expanded = expand_action(&action, &ctx).unwrap();
        let argv = exec::windows_terminal_argv(&expanded, &work, Some(terminal));
        assert_eq!(argv.is_some(), name == "wt", "{name}: {argv:?}");
        assert_eq!(
            run_action(&action, &ctx, Some(terminal)),
            ExecutionOutcome::LaunchedInTerminal
        );
        assert!(appears(&work.join(format!("{name}.tar"))), "{name}");
    }
    assert_eq!(std::fs::read_dir(&work).unwrap().count(), 4);
}

/// Wait for a file with content that another process writes.
fn appears(path: &Path) -> bool {
    (0..200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::metadata(path).is_ok_and(|meta| meta.len() > 0)
    })
}

#[test]
fn backslashes_escape_only_outside_windows() {
    assert_eq!(
        exec::tokenize_exec(r#"a\ b "c\"d\e" 'f\g'"#, true).unwrap(),
        ["a b", r#"c"d\e"#, r"f\g"]
    );
    assert_eq!(
        exec::tokenize_exec(r#"C:\bin\x.exe "\\server\my files" %F"#, false).unwrap(),
        [r"C:\bin\x.exe", r"\\server\my files", "%F"]
    );
    assert_eq!(
        exec::tokenize_exec(r"a \", true),
        Err(ExecError::TrailingBackslash)
    );
    assert_eq!(exec::tokenize_exec("  ", true), Err(ExecError::Empty));
}

#[test]
fn windows_programs_are_found_with_their_extension() {
    let dir = tempfile::tempdir().unwrap();
    // VS Code installs a script without extension next to the one for Windows.
    std::fs::write(dir.path().join("code"), b"").unwrap();
    std::fs::write(dir.path().join("code.cmd"), b"").unwrap();
    let path_env = dir.path().to_string_lossy();
    let found = Some(dir.path().join("code.cmd"));
    assert_eq!(exec::resolve_program("code", &path_env), found);
    assert_eq!(exec::resolve_program("code.cmd", &path_env), found);
    assert_eq!(exec::resolve_program("missing", &path_env), None);
}

/// Run real shells with a file whose name is a command, and check that they only see
/// a name.
#[test]
fn hostile_names_are_never_run() {
    let dir = tempfile::tempdir().unwrap();
    let name = if cfg!(windows) {
        "a & echo x>pwned & $(echo x>pwned) ; %PATH% it's.txt"
    } else {
        "a & touch pwned & $(touch pwned) `touch pwned` \" ; it's.txt"
    };
    let name = name.replace('>', "_");
    let file = dir.path().join(&name);
    std::fs::write(&file, b"x").unwrap();
    let ctx = ActionContext {
        current_dir: dir.path().to_path_buf(),
        selection: vec![ActionItem {
            path: file,
            is_dir: false,
            mime: None,
        }],
    };
    let commands: &[&str] = if cfg!(windows) {
        &[
            "cmd /C 'copy %F out'",
            "cmd /C 'copy \"%F\" out'",
            "cmd /C copy %F out",
            "powershell -NoProfile -Command 'Copy-Item -LiteralPath %F out'",
            "powershell -NoProfile -Command 'Copy-Item -LiteralPath \"%P\\%f\" out'",
            "powershell -NoProfile -Command \"Copy-Item -LiteralPath '%P\\%f' out\"",
        ]
    } else {
        &[
            "cp %F out",
            "sh -c 'cp %F out'",
            "sh -c 'cp \"%P/%f\" out'",
            "sh -c 'cp \"$(printf %%s \"%F\")\" out'",
            "env sh -c 'cp %F out'",
        ]
    };
    for exec in commands {
        let action = CustomAction {
            name: "Copy".into(),
            exec: (*exec).to_owned(),
            ..CustomAction::new_draft()
        };
        assert_eq!(
            run_action(&action, &ctx, None),
            ExecutionOutcome::Succeeded,
            "{exec}"
        );
        assert!(dir.path().join("out").is_file(), "{exec}");
        std::fs::remove_file(dir.path().join("out")).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "{exec}");
    }
}

#[test]
fn store_loads_action_and_nemo_action_and_preserves_order() {
    let dir = tempfile::tempdir().unwrap();
    let store = ActionStore::new(dir.path());

    let mut a1 = CustomAction::new_draft();
    a1.name = "Beta Action".into();
    a1.exec = "echo %P".into();
    let saved1 = store.save_action(&a1).unwrap();

    std::fs::write(
        dir.path().join("alpha.nemo_action"),
        "[Nemo Action]\nName=Alpha\nExec=echo %f\nSelection=s\n",
    )
    .unwrap();
    // Unrelated files are ignored.
    std::fs::write(dir.path().join("README.txt"), "ignore me").unwrap();

    let lib = store.load();
    assert_eq!(lib.actions.len(), 2);
    assert_eq!(lib.actions[0].id, "alpha.nemo_action");
    assert_eq!(lib.actions[1].id, saved1.id);

    // Reorder and verify persistence.
    store
        .save_order(&[saved1.id.clone(), "alpha.nemo_action".into()])
        .unwrap();
    let reordered = store.load();
    assert_eq!(reordered.actions[0].id, saved1.id);
    assert_eq!(reordered.actions[1].id, "alpha.nemo_action");

    let off = store.set_active("alpha.nemo_action", false).unwrap();
    assert!(!off.active);
    assert_eq!(
        std::fs::read_to_string(&off.path).unwrap(),
        "[Nemo Action]\nName=Alpha\nExec=echo %f\nSelection=s\nActive=false\n"
    );
    // A file that is not text is never replaced.
    std::fs::write(&off.path, b"\xff\xfe").unwrap();
    assert!(store.save_action(&off).is_err());
    assert_eq!(std::fs::read(&off.path).unwrap(), b"\xff\xfe");
    assert!(!store.load().find(&off.id).unwrap().is_valid());

    store.delete_action(&saved1.id).unwrap();
    let after_delete = store.load();
    assert_eq!(after_delete.actions.len(), 1);
}

#[test]
fn run_action_reports_success_and_failure_with_exit_code_and_stderr() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = ActionContext {
        current_dir: dir.path().to_path_buf(),
        selection: Vec::new(),
    };

    let mut ok_action = CustomAction::new_draft();
    ok_action.name = "OK".into();
    #[cfg(windows)]
    {
        ok_action.exec = "cmd /C exit 0".into();
    }
    #[cfg(not(windows))]
    {
        ok_action.exec = "sh -c 'exit 0'".into();
    }
    assert_eq!(
        run_action(&ok_action, &ctx, None),
        ExecutionOutcome::Succeeded
    );

    let mut fail_action = CustomAction::new_draft();
    fail_action.name = "Fail".into();
    #[cfg(windows)]
    {
        fail_action.exec = "cmd /C \"echo boom first line 1>&2 & exit /B 7\"".into();
    }
    #[cfg(not(windows))]
    {
        fail_action.exec = "sh -c 'echo boom first line >&2; exit 7'".into();
    }
    match run_action(&fail_action, &ctx, None) {
        ExecutionOutcome::Failed {
            exit_code,
            stderr_line,
        } => {
            assert_eq!(exit_code, Some(7));
            assert!(
                stderr_line
                    .as_deref()
                    .is_some_and(|line| line.contains("boom first line")),
                "unexpected stderr_line: {stderr_line:?}"
            );
        }
        other => panic!("expected Failed, got {other:?}"),
    }

    let missing = CustomAction {
        name: "Missing".into(),
        exec: "cajonera-no-such-program".into(),
        ..CustomAction::new_draft()
    };
    assert!(matches!(
        run_action(&missing, &ctx, None),
        ExecutionOutcome::NotStarted(StartError::Io(_))
    ));
}

#[test]
fn parses_kde_service_menu_with_submenu_localization_and_multiple_actions() {
    let raw = r#"
[Desktop Entry]
Type=Service
X-KDE-ServiceTypes=KonqPopupMenu/Plugin
MimeType=application/zip;application/x-tar;
Actions=extractHere;_SEPARATOR_;extractTo;hiddenAct;
X-KDE-Submenu=Extract
X-KDE-Submenu[es]=Extraer
Icon=archive-extract
TryExec=ark

[Desktop Action extractHere]
Name=Extract archive here
Name[es]=Extraer archivo aquí
Exec=ark --batch --autodestination %F

[Desktop Action extractTo]
Name=Extract archive to...
Name[es]=Extraer archivo en...
Icon=folder-open
Terminal=true
TryExec=tar
Exec=ark --batch --dialog %f

[Desktop Action hiddenAct]
Name=Hidden action
Hidden=true
Exec=ark %f
"#;
    let locales = vec!["es_ES".to_owned(), "es".to_owned()];
    let actions = parse_service_menu_str(
        raw,
        "ark_extract.desktop",
        Path::new("/usr/share/kio/servicemenus/ark_extract.desktop"),
        &locales,
    );
    assert_eq!(actions.len(), 2);

    let first = &actions[0];
    assert_eq!(first.id, "kde:ark_extract.desktop#extractHere");
    assert_eq!(first.source, ActionSource::KdeServiceMenu);
    assert!(first.is_kde_service_menu());
    assert_eq!(first.name, "Extraer archivo aquí");
    assert_eq!(first.group.as_deref(), Some("Extraer"));
    assert_eq!(first.icon.as_deref(), Some("archive-extract"));
    assert_eq!(first.exec, "ark --batch --autodestination %F");
    assert_eq!(first.selection, SelectionRule::Any);
    assert_eq!(
        first.mimetypes,
        vec!["application/zip", "application/x-tar"]
    );
    assert_eq!(
        first.dependencies,
        vec![Dependency {
            target: "ark".into(),
            negated: false,
        }]
    );
    assert!(!first.terminal);
    assert!(first.active);

    let second = &actions[1];
    assert_eq!(second.id, "kde:ark_extract.desktop#extractTo");
    assert_eq!(second.name, "Extraer archivo en...");
    assert_eq!(second.icon.as_deref(), Some("folder-open"));
    assert_eq!(second.selection, SelectionRule::Single);
    assert!(second.terminal);
    assert_eq!(
        second.dependencies,
        vec![
            Dependency {
                target: "ark".into(),
                negated: false,
            },
            Dependency {
                target: "tar".into(),
                negated: false,
            },
        ]
    );
}

#[test]
fn kde_service_menu_filters_non_service_hidden_and_supports_kf6_and_legacy_keys() {
    let app_desktop = "[Desktop Entry]\nType=Application\nName=App\nExec=app %F\n";
    assert!(
        parse_service_menu_str(app_desktop, "app.desktop", Path::new("app.desktop"), &[])
            .is_empty()
    );

    let hidden = "[Desktop Entry]\nType=Service\nHidden=true\nActions=a;\n[Desktop Action a]\nName=A\nExec=echo %f\n";
    assert!(parse_service_menu_str(hidden, "h.desktop", Path::new("h.desktop"), &[]).is_empty());

    let non_popup = "[Desktop Entry]\nType=Service\nX-KDE-ServiceTypes=KParts/ReadOnlyPart\nActions=a;\n[Desktop Action a]\nName=A\nExec=echo %f\n";
    assert!(
        parse_service_menu_str(non_popup, "kpart.desktop", Path::new("kpart.desktop"), &[])
            .is_empty()
    );

    // KF6 service menu without X-KDE-ServiceTypes.
    let kf6 = r#"
[Desktop Entry]
Type=Service
MimeType=all/allfiles;
ExcludeMimeTypes=application/octet-stream;
Actions=open;

[Desktop Action open]
Name=Inspect\sfile
Exec=stat %f
"#;
    let parsed = parse_service_menu_str(kf6, "kf6.desktop", Path::new("kf6.desktop"), &[]);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].name, "Inspect file");
    assert_eq!(
        parsed[0].mimetypes,
        vec!["all/allfiles", "!application/octet-stream"]
    );

    // Legacy ServiceTypes carrying MIME types + explicit URL count rules.
    let legacy = r#"
[Desktop Entry]
Type=Service
ServiceTypes=KonqPopupMenu/Plugin;image/png;image/jpeg;
X-KDE-RequiredNumberOfUrls=2
Actions=diff;

[Desktop Action diff]
Name=Compare images
Exec=compare %F
"#;
    let parsed = parse_service_menu_str(legacy, "diff.desktop", Path::new("diff.desktop"), &[]);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].mimetypes, vec!["image/png", "image/jpeg"]);
    assert_eq!(parsed[0].selection, SelectionRule::Exact(2));

    let min_urls = r#"
[Desktop Entry]
Type=Service
MimeType=all/all;
X-KDE-MinNumberOfUrls=2
Actions=merge;

[Desktop Action merge]
Name=Merge
Exec=merge %F
"#;
    let parsed = parse_service_menu_str(min_urls, "m.desktop", Path::new("m.desktop"), &[]);
    assert_eq!(parsed[0].selection, SelectionRule::Multiple);
}

#[test]
fn kde_mimetypes_support_all_allfiles_directory_and_exclusions() {
    let file = item("/tmp/photo.png", false, Some("image/png"));
    let bin = item("/tmp/blob.bin", false, Some("application/octet-stream"));
    let dir = item("/tmp/folder", true, None);

    assert!(matches_mimetypes(
        &["all/all".into()],
        std::slice::from_ref(&file)
    ));
    assert!(matches_mimetypes(
        &["all/all".into()],
        std::slice::from_ref(&dir)
    ));
    assert!(matches_mimetypes(
        &["all/all".into()],
        &[file.clone(), dir.clone()]
    ));

    assert!(matches_mimetypes(
        &["all/allfiles".into()],
        std::slice::from_ref(&file)
    ));
    assert!(!matches_mimetypes(
        &["all/allfiles".into()],
        std::slice::from_ref(&dir)
    ));
    assert!(!matches_mimetypes(
        &["all/allfiles".into()],
        &[file.clone(), dir.clone()]
    ));

    assert!(matches_mimetypes(
        &["inode/directory".into()],
        std::slice::from_ref(&dir)
    ));
    assert!(!matches_mimetypes(
        &["inode/directory".into()],
        std::slice::from_ref(&file)
    ));

    // Negated exclusion with all/allfiles.
    let patterns = vec![
        "all/allfiles".to_owned(),
        "!application/octet-stream".to_owned(),
    ];
    assert!(matches_mimetypes(&patterns, &[file]));
    assert!(!matches_mimetypes(&patterns, &[bin]));
    assert!(!matches_mimetypes(&patterns, &[dir]));
}

#[test]
fn kde_placeholders_expand_safely_in_direct_argv_and_explicit_shells() {
    let ctx = ActionContext {
        current_dir: PathBuf::from("/home/user/docs"),
        selection: vec![
            item("/home/user/docs/a $(whoami).txt", false, Some("text/plain")),
            item("/home/user/other/b;rm.txt", false, Some("text/plain")),
        ],
    };

    let mut action = CustomAction::new_draft();
    action.source = ActionSource::KdeServiceMenu;
    action.name = "Inspect %f".into();
    action.path = PathBuf::from("/usr/share/kio/servicemenus/inspect.desktop");
    action.icon = Some("utilities-terminal".into());

    // KDE display_name does not expand Nemo `%f` placeholders.
    assert_eq!(display_name(&action, &ctx), "Inspect %f");

    // %f is full path (not basename), %u is URI, %d is parent dir, %n is basename,
    // %i is --icon <name>, %c is name, %k is desktop file path, %% is %.
    action.exec =
        "tool %i --name=%c --file=%k --one %f --uri %u --dir %d --base %n --pct 100%%".into();
    let expanded = expand_action(&action, &ctx).unwrap();
    assert_eq!(expanded.program, "tool");
    assert_eq!(
        expanded.args,
        vec![
            "--icon",
            "utilities-terminal",
            "--name=Inspect %f",
            "--file=/usr/share/kio/servicemenus/inspect.desktop",
            "--one",
            "/home/user/docs/a $(whoami).txt",
            "--uri",
            "file:///home/user/docs/a%20%24%28whoami%29.txt",
            "--dir",
            "/home/user/docs",
            "--base",
            "a $(whoami).txt",
            "--pct",
            "100%",
        ]
    );
    assert!(!expanded.uses_explicit_shell());

    // Multi-item %F, %U, %D, %N expand into separate arguments without shell parsing.
    action.exec = "tool %F -- %U -- %D -- %N".into();
    let expanded = expand_action(&action, &ctx).unwrap();
    assert_eq!(
        expanded.args,
        vec![
            "/home/user/docs/a $(whoami).txt",
            "/home/user/other/b;rm.txt",
            "--",
            "file:///home/user/docs/a%20%24%28whoami%29.txt",
            "file:///home/user/other/b%3Brm.txt",
            "--",
            "/home/user/docs",
            "/home/user/other",
            "--",
            "a $(whoami).txt",
            "b;rm.txt",
        ]
    );

    // %i omitted when no icon is set.
    action.icon = None;
    action.exec = "tool %i %f".into();
    let expanded = expand_action(&action, &ctx).unwrap();
    assert_eq!(expanded.args, vec!["/home/user/docs/a $(whoami).txt"]);

    // Explicit shell (`sh -c`) binds KDE placeholders via variables so metacharacters cannot execute.
    action.exec = "sh -c 'ls -la %d && echo %f'".into();
    let expanded = expand_action(&action, &ctx).unwrap();
    assert!(expanded.uses_explicit_shell());
    assert_eq!(expanded.program, "sh");
    assert_eq!(expanded.args[0], "-c");
    let script = &expanded.args[1];
    assert!(script.contains("cajonera_1=/home/user/docs\n"), "{script}");
    assert!(
        script.contains("cajonera_2='/home/user/docs/a $(whoami).txt'"),
        "{script}"
    );
    assert!(
        script.contains("ls -la \"$cajonera_1\" && echo \"$cajonera_2\""),
        "{script}"
    );
}

#[test]
fn kde_discovery_shadows_by_filename_and_store_persists_toggle_and_order() {
    let dir = tempfile::tempdir().unwrap();
    let actions_dir = dir.path().join("actions");
    let user_kde = dir.path().join("user-kio");
    let sys_kde = dir.path().join("sys-kio");
    std::fs::create_dir_all(&actions_dir).unwrap();
    std::fs::create_dir_all(&user_kde).unwrap();
    std::fs::create_dir_all(&sys_kde).unwrap();

    // User .action file.
    std::fs::write(
        actions_dir.join("mine.action"),
        "[Nemo Action]\nName=Mine\nExec=echo %F\n",
    )
    .unwrap();

    // System KDE menu + user override of the same filename.
    std::fs::write(
        sys_kde.join("convert.desktop"),
        "[Desktop Entry]\nType=Service\nMimeType=image/*;\nActions=go;\n[Desktop Action go]\nName=System Convert\nExec=convert %f\n",
    )
    .unwrap();
    std::fs::write(
        user_kde.join("convert.desktop"),
        "[Desktop Entry]\nType=Service\nMimeType=image/*;\nActions=go;\n[Desktop Action go]\nName=User Convert\nExec=magick %f\n",
    )
    .unwrap();

    // System KDE menu hidden by user override with Hidden=true.
    std::fs::write(
        sys_kde.join("suppressed.desktop"),
        "[Desktop Entry]\nType=Service\nMimeType=all/all;\nActions=hi;\n[Desktop Action hi]\nName=Suppressed\nExec=echo %f\n",
    )
    .unwrap();
    std::fs::write(
        user_kde.join("suppressed.desktop"),
        "[Desktop Entry]\nType=Service\nHidden=true\n",
    )
    .unwrap();

    let store = ActionStore::with_service_menu_dirs(
        &actions_dir,
        vec![user_kde.clone(), sys_kde.clone()],
        vec!["en".into()],
    );
    let lib = store.load();
    assert_eq!(lib.actions.len(), 2);
    let kde_act = lib.find("kde:convert.desktop#go").expect("user override");
    assert_eq!(kde_act.name, "User Convert");
    assert_eq!(kde_act.exec, "magick %f");
    assert!(kde_act.active);
    assert!(lib.find("kde:suppressed.desktop#hi").is_none());

    // Toggling active state persists in disabled-kde.txt without touching the .desktop file.
    let desktop_before = std::fs::read_to_string(&kde_act.path).unwrap();
    let toggled = store.set_active("kde:convert.desktop#go", false).unwrap();
    assert!(!toggled.active);
    assert_eq!(
        std::fs::read_to_string(&kde_act.path).unwrap(),
        desktop_before
    );
    assert!(!store.load().find("kde:convert.desktop#go").unwrap().active);

    // Re-enabling works.
    let reenabled = store.set_active("kde:convert.desktop#go", true).unwrap();
    assert!(reenabled.active);
    assert!(store.load().find("kde:convert.desktop#go").unwrap().active);

    // Ordering mixes user and KDE actions.
    store
        .save_order(&["mine.action".into(), "kde:convert.desktop#go".into()])
        .unwrap();
    let ordered: Vec<String> = store.load().actions.into_iter().map(|a| a.id).collect();
    assert_eq!(ordered, vec!["mine.action", "kde:convert.desktop#go"]);

    // Read-only KDE actions cannot be saved or deleted.
    assert_eq!(
        store
            .delete_action("kde:convert.desktop#go")
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        store.save_action(kde_act).unwrap_err().kind(),
        std::io::ErrorKind::PermissionDenied
    );
}

#[test]
fn kde_comma_separated_servicetypes_url_bounds_mime_inheritance_and_background_folder() {
    // 1. Comma-separated legacy ServiceTypes.
    let comma = r#"
[Desktop Entry]
Type=Service
ServiceTypes=KonqPopupMenu/Plugin,all/allfiles
Actions=run;

[Desktop Action run]
Name=Run on files
Exec=echo %F
"#;
    let parsed = parse_service_menu_str(comma, "comma.desktop", Path::new("comma.desktop"), &[]);
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].mimetypes, vec!["all/allfiles"]);

    // 2. Arbitrary X-KDE-MinNumberOfUrls / X-KDE-MaxNumberOfUrls bounds.
    let bounded = r#"
[Desktop Entry]
Type=Service
MimeType=all/all;
X-KDE-MinNumberOfUrls=3
X-KDE-MaxNumberOfUrls=5
Actions=batch;

[Desktop Action batch]
Name=Batch
Exec=batch %F
"#;
    let parsed = parse_service_menu_str(bounded, "b.desktop", Path::new("b.desktop"), &[]);
    assert_eq!(
        parsed[0].selection,
        SelectionRule::Range {
            min: Some(3),
            max: Some(5)
        }
    );
    assert!(!matches_selection(parsed[0].selection, 2));
    assert!(matches_selection(parsed[0].selection, 3));
    assert!(matches_selection(parsed[0].selection, 5));
    assert!(!matches_selection(parsed[0].selection, 6));

    // 3. MIME inheritance (built-in rules + custom subclasses table).
    let json_file = item("/tmp/config.json", false, Some("application/json"));
    let svg_file = item("/tmp/logo.svg", false, Some("image/svg+xml"));
    assert!(matches_mimetypes(
        &["text/plain".into()],
        std::slice::from_ref(&json_file)
    ));
    assert!(matches_mimetypes(
        &["application/xml".into()],
        std::slice::from_ref(&svg_file)
    ));
    assert!(matches_mimetypes(
        &["text/plain".into()],
        std::slice::from_ref(&svg_file)
    ));

    let mut subclasses = std::collections::HashMap::new();
    matching::parse_subclasses_into("application/x-custom text/plain\n", &mut subclasses);
    assert!(matching::mime_matches_pattern_with_subclasses(
        "application/x-custom",
        "text/plain",
        &subclasses
    ));
    assert!(!matching::mime_matches_pattern_with_subclasses(
        "application/octet-stream",
        "text/plain",
        &subclasses
    ));

    // 4. Empty-folder background context targets current_dir for KDE folder menus.
    let folder_menu = r#"
[Desktop Entry]
Type=Service
MimeType=inode/directory;
Actions=term;

[Desktop Action term]
Name=Open here
Exec=tool %F -- %f
"#;
    let folder_action =
        &parse_service_menu_str(folder_menu, "dir.desktop", Path::new("dir.desktop"), &[])[0];
    let file_only_menu = r#"
[Desktop Entry]
Type=Service
MimeType=all/allfiles;
Actions=stat;

[Desktop Action stat]
Name=Stat file
Exec=stat %f
"#;
    let file_only_action =
        &parse_service_menu_str(file_only_menu, "f.desktop", Path::new("f.desktop"), &[])[0];

    let bg_ctx = ActionContext {
        current_dir: PathBuf::from("/home/user/project"),
        selection: Vec::new(),
    };
    assert!(is_applicable(folder_action, &bg_ctx));
    assert!(!is_applicable(file_only_action, &bg_ctx));
    let expanded = expand_action(folder_action, &bg_ctx).unwrap();
    assert_eq!(
        expanded.args,
        vec!["/home/user/project", "--", "/home/user/project"]
    );
}

#[cfg(unix)]
#[test]
fn kde_local_service_menus_require_executable_bit() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let local_dir = dir.path().join("local-kio");
    std::fs::create_dir_all(&local_dir).unwrap();

    let untrusted = local_dir.join("untrusted.desktop");
    std::fs::write(
        &untrusted,
        "[Desktop Entry]\nType=Service\nMimeType=all/all;\nActions=a;\n[Desktop Action a]\nName=Untrusted\nExec=echo %f\n",
    )
    .unwrap();
    std::fs::set_permissions(&untrusted, std::fs::Permissions::from_mode(0o644)).unwrap();

    let trusted = local_dir.join("trusted.desktop");
    std::fs::write(
        &trusted,
        "[Desktop Entry]\nType=Service\nMimeType=all/all;\nActions=a;\n[Desktop Action a]\nName=Trusted\nExec=echo %f\n",
    )
    .unwrap();
    std::fs::set_permissions(&trusted, std::fs::Permissions::from_mode(0o755)).unwrap();

    let loaded = load_service_menus_from(
        &[ServiceMenuDir {
            path: local_dir,
            require_executable: true,
        }],
        &[],
    );
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].name, "Trusted");
}
