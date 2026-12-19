use super::inspect_source;

fn evidence(source: &str, calls: &[&str]) -> Option<super::Evidence> {
    let calls = calls
        .iter()
        .map(|call| (*call).to_owned())
        .collect::<Vec<_>>();
    inspect_source(source, "regression", &calls)
}

#[test]
fn accepts_direct_function_and_method_calls_with_an_assertion_macro() {
    let source = r#"
        #[test]
        fn regression() {
            let repo = Repository::open::<Mode>();
            let state = repo.save::<Mode>();
            assert_eq!(state, expected_state());
        }
    "#;
    let evidence = evidence(source, &["open", "save", "expected_state"]).unwrap();
    assert!(evidence.missing_calls.is_empty());
    assert!(evidence.has_assertion);
}

#[test]
fn comments_literals_and_macro_calls_do_not_supply_required_calls_or_assertions() {
    let source = r#"
        #[test]
        fn regression() {
            // load_state(); assert_eq!(1, 1);
            let note = "save_state(); assert!(true)";
            helper_macro!();
        }
    "#;
    let evidence = evidence(source, &["load_state", "save_state", "helper_macro"]).unwrap();
    assert_eq!(
        evidence.missing_calls,
        ["load_state", "save_state", "helper_macro"]
    );
    assert!(!evidence.has_assertion);
}

#[test]
fn nested_functions_macro_definitions_and_attributes_do_not_count() {
    let source = r#"
        #[test]
        fn regression() {
            #[cfg_attr(any(), allow(load_state()))]
            let value = 1;
            fn helper() {
                save_state();
                assert_eq!(1, 1);
            }
            macro_rules! shortcut {
                () => {{ load_state(); assert!(true); }};
            }
            let _ = value;
        }
    "#;
    let evidence = evidence(source, &["allow", "save_state", "load_state"]).unwrap();
    assert_eq!(
        evidence.missing_calls,
        ["allow", "save_state", "load_state"]
    );
    assert!(!evidence.has_assertion);
}

#[test]
fn macro_rules_with_trivia_and_any_definition_delimiter_do_not_count() {
    let source = r#"
        #[test]
        fn regression() {
            macro_rules /* gap */ ! /* gap */ unused { () => {{ load_state(); }} }
            macro_rules! parens ( () => ( save_state(); ) );
            macro_rules! brackets [ () => [ delete_state(); ] ];
        }
    "#;
    let found = evidence(source, &["load_state", "save_state", "delete_state"]).unwrap();
    assert_eq!(
        found.missing_calls,
        ["load_state", "save_state", "delete_state"]
    );
}

#[test]
fn raw_identifier_macro_rules_definition_does_not_supply_calls_or_assertions() {
    let source = r#"
        #[test]
        fn regression() {
            macro_rules! r#unused { () => {{ load_state(); assert!(true); }} }
        }
    "#;
    let found = evidence(source, &["load_state"]).unwrap();
    assert_eq!(found.missing_calls, ["load_state"]);
    assert!(!found.has_assertion);
}

#[test]
fn matches_expression_counts_but_pattern_and_nested_stringify_do_not() {
    let source = r#"
        #[test]
        fn regression() {
            assert!(matches!(load_state(), Ok(save_state())));
            assert!(matches!(value, Ok(delete_state())));
            assert!(stringify!(persist_state()).len() > 0);
        }
    "#;
    let found = evidence(
        source,
        &["load_state", "save_state", "delete_state", "persist_state"],
    )
    .unwrap();
    assert_eq!(
        found.missing_calls,
        ["save_state", "delete_state", "persist_state"]
    );
    assert!(found.has_assertion);
}

#[test]
fn matches_expression_keeps_turbofish_type_commas_inside_the_expression() {
    let source = r#"
        #[test]
        fn regression() {
            assert!(matches!(load_state::<A, B>(validate_state()), Ok(_)));
        }
    "#;
    let found = evidence(source, &["load_state", "validate_state"]).unwrap();
    assert!(found.missing_calls.is_empty());
    assert!(found.has_assertion);
}

#[test]
fn malformed_generic_call_does_not_supply_required_call_evidence() {
    let source = "#[test] fn regression() { load::<A<B<C>>(); assert!(true); }";
    let found = evidence(source, &["load"]).unwrap();
    assert_eq!(found.missing_calls, ["load"]);
    assert!(found.has_assertion);
}

#[test]
fn malformed_generic_rescans_share_a_bounded_work_budget() {
    let code = "load::<".repeat(1_024);
    let mut budget = code.len().saturating_mul(2);
    assert!(!super::has_direct_call(&code, "load", &mut budget));
    assert!(budget < code.len());
}

#[test]
fn generic_call_nesting_is_capped() {
    let source = format!(
        "#[test] fn regression() {{ load::<{}A{}(); assert!(true); }}",
        "<".repeat(257),
        ">".repeat(257),
    );
    let found = evidence(&source, &["load"]).unwrap();
    assert_eq!(found.missing_calls, ["load"]);
}

#[test]
fn unterminated_nested_functions_abort_scanning_after_one_pass() {
    let mut code = b"fn ".repeat(100_000);
    code.push(b'}');

    super::mask_nested_functions(&mut code);

    assert!(code.iter().all(u8::is_ascii_whitespace));
}

#[test]
fn unmatched_nested_attributes_abort_scanning_after_one_pass() {
    let mut code = b"#[".repeat(100_000);

    super::mask_attributes(&mut code);

    assert!(code.iter().all(u8::is_ascii_whitespace));
}

#[test]
fn malformed_function_inside_macro_cannot_supply_later_call_or_assertion_evidence() {
    let source = "#[test] fn regression(){ let _ = stringify!(fn ); fn hidden(){ load(); save(); assert!(true); } }";
    let found = evidence(source, &["load", "save"]).unwrap();
    assert_eq!(found.missing_calls, ["load", "save"]);
    assert!(!found.has_assertion);
}

#[test]
fn calls_and_assertions_in_a_separate_test_do_not_satisfy_the_named_test() {
    let source = r#"
        #[test]
        fn regression() { helper(); }
        #[test]
        fn other_test() { load_state(); assert!(true); }
    "#;
    let evidence = evidence(source, &["load_state"]).unwrap();
    assert_eq!(evidence.missing_calls, ["load_state"]);
    assert!(!evidence.has_assertion);
}

#[test]
fn macro_arguments_cannot_supply_a_required_test_declaration() {
    let source =
        "const _: &str = stringify! { #[test] fn regression() { load(); assert!(true); } };";
    assert!(evidence(source, &["load"]).is_none());
}

#[test]
fn macro_argument_attribute_cannot_supply_a_later_test_declaration() {
    let source =
        "const _: &str = stringify!(#[test]); fn regression() { load(); save(); assert!(true); }";
    assert!(evidence(source, &["load", "save"]).is_none());
}

#[test]
fn requires_every_designated_call_and_one_assertion_macro() {
    let source = "#[test] fn regression() { first(); assert_ne!(1, 2); }";
    let evidence = evidence(source, &["first", "second"]).unwrap();
    assert_eq!(evidence.missing_calls, ["second"]);
    assert!(evidence.has_assertion);
}

#[test]
fn arbitrary_macro_tokens_do_not_supply_calls_or_assertions() {
    let source = r#"#[test]
        fn regression() {
            stringify!(load_state(); save_state(); assert!(true));
            custom_macro!({ load_state(); save_state(); assert!(true); });
        }
    "#;
    let evidence = evidence(source, &["load_state", "save_state"]).unwrap();
    assert_eq!(evidence.missing_calls, ["load_state", "save_state"]);
    assert!(!evidence.has_assertion);
}

#[test]
fn assertion_macros_keep_calls_but_require_a_real_delimited_macro_call() {
    let source = "#[test] fn regression() { assert != 0; assert_eq!(load_state(), 1); }";
    let found = evidence(source, &["load_state"]).unwrap();
    assert!(found.missing_calls.is_empty());
    assert!(found.has_assertion);

    let source = "#[test] fn regression() { assert != 0; }";
    assert!(!evidence(source, &[]).unwrap().has_assertion);
}

#[test]
fn partial_unicode_identifier_does_not_match_an_ascii_call_name() {
    let source = "#[test] fn regression() { éload_state(); assert!(true); }";
    let evidence = evidence(source, &["load_state"]).unwrap();
    assert_eq!(evidence.missing_calls, ["load_state"]);
    assert!(evidence.has_assertion);
}

#[test]
fn duplicate_test_leaf_names_across_modules_are_ambiguous() {
    let source = r#"
        mod a { #[test] fn regression() { load_state(); assert!(true); } }
        mod b { #[test] fn regression() { assert!(true); } }
    "#;
    assert!(evidence(source, &["load_state"]).is_none());
}
