use super::has_non_test_token_delta;

#[test]
fn whitespace_and_comments_are_not_source_changes() {
    assert!(!has_non_test_token_delta(
        b"pub fn repair() { let _ = 1..=2; }",
        b"// note\npub fn repair(){let _=1 ..= 2;}\n"
    ));
}

#[test]
fn cfg_test_module_edits_are_not_production_source_changes() {
    assert!(!has_non_test_token_delta(
        b"pub fn repair() { 1 + 2 } #[cfg(test)] mod tests { fn old() {} }",
        b"pub fn repair() { 1 + 2 } #[cfg(test)] mod tests { fn new() {} }"
    ));
}

#[test]
fn test_functions_and_cfg_test_functions_are_excluded() {
    assert!(!has_non_test_token_delta(
        b"pub fn repair() {} #[test] fn old() {}",
        b"pub fn repair() {} #[test] fn new() {}"
    ));
    assert!(!has_non_test_token_delta(
        b"pub fn repair() {} #[cfg(test)] fn old() {}",
        b"pub fn repair() {} #[cfg(test)] fn new() {}"
    ));
    assert!(!has_non_test_token_delta(
        b"pub fn repair() {} #[tokio::test] async fn old() {}",
        b"pub fn repair() {} #[tokio::test] async fn new() {}"
    ));
    assert!(!has_non_test_token_delta(
        b"pub fn repair() {} #[tokio::test(flavor = \"current_thread\")] async fn old() {}",
        b"pub fn repair() {} #[tokio::test(flavor = \"current_thread\")] async fn new() {}"
    ));
}

#[test]
fn compound_test_cfg_items_are_excluded_and_ambiguous_cfg_is_rejected() {
    assert!(!has_non_test_token_delta(
        b"pub fn repair() {} #[cfg(all(test, unix))] mod tests { fn old() {} }",
        b"pub fn repair() {} #[cfg(all(test, unix))] mod tests { fn new() {} }"
    ));
    for source in [
        b"pub fn repair() {} #[cfg(any(test, unix))] mod conditional { fn value() {} }".as_slice(),
        b"pub fn repair() {} #[cfg_attr(test, allow(dead_code))] mod conditional { fn value() {} }"
            .as_slice(),
    ] {
        assert!(!has_non_test_token_delta(b"pub fn repair() {}", source));
    }
    assert!(has_non_test_token_delta(
        b"pub fn repair() {} #[cfg(not(test))] fn old() {}",
        b"pub fn repair() {} #[cfg(not(test))] fn new() {}"
    ));
    assert!(!has_non_test_token_delta(
        b"pub fn repair() {} #[cfg(any())] fn placeholder() {}",
        b"pub fn repair() {} #[cfg(any())] fn placeholder() { unreachable!() }"
    ));
}

#[test]
fn nested_inner_cfg_test_is_rejected_as_test_only_content() {
    assert!(!has_non_test_token_delta(
        b"pub fn repair() {} mod nested { #![cfg(test)] fn old() {} }",
        b"pub fn repair() {} mod nested { #![cfg(test)] fn new() {} }"
    ));
}

#[test]
fn unsupported_test_only_items_fail_closed() {
    for (reviewed, current) in [
        (
            b"pub fn repair() {} #[cfg(test)] const TEST_VALUE: u8 = 1;".as_slice(),
            b"pub fn repair() {} #[cfg(test)] const TEST_VALUE: u8 = 2;".as_slice(),
        ),
        (
            b"pub fn repair() {} #[cfg(test)] use crate::old_test;".as_slice(),
            b"pub fn repair() {} #[cfg(test)] use crate::new_test;".as_slice(),
        ),
        (
            b"pub fn repair() {} #[cfg(test)] struct TestValue { old: u8 }".as_slice(),
            b"pub fn repair() {} #[cfg(test)] struct TestValue { new: u8 }".as_slice(),
        ),
        (
            b"pub fn repair() {} #[cfg(test)] impl TestValue { fn old() {} }".as_slice(),
            b"pub fn repair() {} #[cfg(test)] impl TestValue { fn new() {} }".as_slice(),
        ),
    ] {
        assert!(!has_non_test_token_delta(reviewed, current));
    }
}

#[test]
fn crate_level_cfg_test_excludes_the_entire_source_file() {
    assert!(!has_non_test_token_delta(
        b"#![cfg(test)] fn old_test_only_item() {}",
        b"#![cfg(test)] fn new_test_only_item() {}"
    ));
}

#[test]
fn stacked_attributes_are_consumed_once_before_test_items() {
    assert!(!has_non_test_token_delta(
        b"pub fn repair() {} #[allow(dead_code)] #[cfg(test)] mod tests { fn old() {} }",
        b"pub fn repair() {} #[allow(dead_code)] #[cfg(test)] mod tests { fn new() {} }"
    ));
}

#[test]
fn production_attribute_prefixes_remain_in_the_compared_source() {
    assert!(has_non_test_token_delta(
        b"#[allow(dead_code)] pub fn repair() { 1 }",
        b"#[allow(dead_code)] pub fn repair() { 2 }"
    ));
}

#[test]
fn oversized_attribute_prefix_fails_closed() {
    let mut reviewed = b"pub fn repair() {} ".to_vec();
    let mut current = reviewed.clone();
    let attributes = b"#[allow(dead_code)] ".repeat(3_000);
    reviewed.extend_from_slice(&attributes);
    current.extend_from_slice(&attributes);
    reviewed.extend_from_slice(b"#[cfg(test)] mod tests { fn old() {} }");
    current.extend_from_slice(b"#[cfg(test)] mod tests { fn new() {} }");
    assert!(!has_non_test_token_delta(&reviewed, &current));
}

#[test]
fn cfg_test_semicolon_module_does_not_scan_into_later_items() {
    assert!(has_non_test_token_delta(
        b"#[cfg(test)] mod tests; pub fn repair() { 1 }",
        b"#[cfg(test)] mod tests; pub fn repair() { 2 }"
    ));
    assert!(!has_non_test_token_delta(
        b"pub fn repair() {} #[cfg(test)] mod tests;",
        b"pub fn repair() {} #[cfg(test)] mod tests { fn extra() {} }"
    ));
}

#[test]
fn production_token_changes_are_detected() {
    assert!(has_non_test_token_delta(
        b"pub fn repair() { 1 + 2 }",
        b"pub fn repair() { 1 + 3 }"
    ));
}

#[test]
fn numeric_method_call_spacing_does_not_create_a_source_delta() {
    assert!(!has_non_test_token_delta(
        b"pub fn repair() { 1_i32.abs(); }",
        b"pub fn repair() { 1_i32 .abs(); }"
    ));
}

#[test]
fn mixed_production_source_strips_only_supported_test_guards() {
    let reviewed = br#"
        #[cfg(test)] use crate::old_test;
        #[cfg(test)] thread_local! { static OLD: u8 = 1; }
        #[cfg(test)] pub(crate) fn helper() { old(); }
        #[cfg(test)] pub(crate) mod test_support { pub fn old() {} }
        pub fn repair() {
            #[cfg(test)] if let Err(err) = inject() { return Err(err); }
            #[cfg(test)] let value = old_value();
            #[cfg(not(test))] let value = production_value();
            let _ = value;
            1
        }
    "#;
    let guarded_changes = br#"
        #[cfg(test)] use crate::new_test;
        #[cfg(test)] thread_local! { static NEW: u8 = 2; }
        #[cfg(test)] pub(crate) fn helper() { new(); }
        #[cfg(test)] pub(crate) mod test_support { pub fn new() {} }
        pub fn repair() {
            #[cfg(test)] if let Err(err) = inject_new() { return Err(err); }
            #[cfg(test)] let value = new_value();
            #[cfg(not(test))] let value = production_value();
            let _ = value;
            1
        }
    "#;
    assert!(!has_non_test_token_delta(reviewed, guarded_changes));

    let production_change = br#"
        #[cfg(test)] use crate::new_test;
        #[cfg(test)] thread_local! { static NEW: u8 = 2; }
        #[cfg(test)] pub(crate) fn helper() { new(); }
        #[cfg(test)] pub(crate) mod test_support { pub fn new() {} }
        pub fn repair() {
            #[cfg(test)] if let Err(err) = inject_new() { return Err(err); }
            #[cfg(test)] let value = new_value();
            #[cfg(not(test))] let value = production_value();
            let _ = value;
            2
        }
    "#;
    assert!(has_non_test_token_delta(reviewed, production_change));
}

#[test]
fn test_guard_if_let_struct_pattern_body_is_removed_as_one_range() {
    let reviewed =
        b"pub fn repair() { #[cfg(test)] if let Probe::Hit { code } = probe() { consume(code); } }";
    let body_only_change = b"pub fn repair() { #[cfg(test)] if let Probe::Hit { code } = probe() { consume(updated_code); } }";
    assert!(!has_non_test_token_delta(reviewed, body_only_change));

    let production_change = b"pub fn repair() { #[cfg(test)] if let Probe::Hit { code } = probe() { consume(code); } actual_change(); }";
    assert!(has_non_test_token_delta(reviewed, production_change));
}

#[test]
fn cfg_test_call_statements_are_excluded_without_swallowing_production_code() {
    let reviewed = b"pub fn save() { persist(); }";
    let guarded_only =
        b"pub fn save() { #[cfg(test)] probe().map_err(|x| { convert(x) })?; persist(); }";
    assert!(!has_non_test_token_delta(reviewed, guarded_only));

    let production_delta =
        b"pub fn save() { #[cfg(test)] probe().map_err(|x| { convert(x) })?; persist_changed(); }";
    assert!(has_non_test_token_delta(reviewed, production_delta));
}

#[test]
fn cfg_test_call_closures_and_nested_macros_are_excluded_as_one_statement() {
    let reviewed = br#"
        pub fn save() {
            #[cfg(test)] persist(format!("{value}", value = probe()));
            #[cfg(test)] PROBE.with(|slot| { if let Some(f) = slot.borrow_mut().take() { f(data); } });
            persist();
        }
    "#;
    let guarded_only = br#"
        pub fn save() {
            #[cfg(test)] persist(format!("{value}", value = probe()));
            #[cfg(test)] PROBE.with(|slot| { if let Some(f) = slot.borrow_mut().take() { f(updated_data); } });
            persist();
        }
    "#;
    assert!(!has_non_test_token_delta(reviewed, guarded_only));

    let production_delta = br#"
        pub fn save() {
            #[cfg(test)] persist(format!("{value}", value = probe()));
            #[cfg(test)] PROBE.with(|slot| { if let Some(f) = slot.borrow_mut().take() { f(updated_data); } });
            persist_changed();
        }
    "#;
    assert!(has_non_test_token_delta(reviewed, production_delta));
}

#[test]
fn ambiguous_or_malformed_cfg_test_calls_fail_closed() {
    for source in [
        b"pub fn save() { #[cfg(test)] persist() }".as_slice(),
        b"pub fn save() { #[cfg(test)] persist(,); }".as_slice(),
        b"pub fn save() { #[cfg(test)] persist(format!(\"x\"); }".as_slice(),
        b"pub fn save() { #[cfg(test)] ::persist(); }".as_slice(),
        b"pub fn save() { #[cfg(test)] persist(#[allow(unused)] probe); }".as_slice(),
        b"pub fn save() { #[cfg(test)] persist() + format!(\"x\"); }".as_slice(),
        b"pub fn save() { #[cfg(test)] vec![1].clear(); persist(); }".as_slice(),
        b"pub fn save() { #[cfg(test)] helper! {}.clear(); persist(); }".as_slice(),
        b"pub fn save() { #[cfg(test)] if true {}.then(|| {}); persist(); }".as_slice(),
    ] {
        assert!(!has_non_test_token_delta(b"pub fn save() {}", source));
    }
}

#[test]
fn guarded_if_keeps_unambiguous_production_tails_in_the_comparison() {
    for (reviewed, current) in [
        (
            b"pub fn repair() -> i32 { #[cfg(test)] if true {}; 1 }".as_slice(),
            b"pub fn repair() -> i32 { #[cfg(test)] if true {}; 2 }".as_slice(),
        ),
        (
            b"pub fn repair() -> i32 { #[cfg(test)] if true {} 1 }".as_slice(),
            b"pub fn repair() -> i32 { #[cfg(test)] if true {} 2 }".as_slice(),
        ),
        (
            b"pub fn repair() { #[cfg(test)] if true {} value }".as_slice(),
            b"pub fn repair() { #[cfg(test)] if true {} changed }".as_slice(),
        ),
        (
            b"pub fn repair() { #[cfg(test)] if true {} save() }".as_slice(),
            b"pub fn repair() { #[cfg(test)] if true {} persist() }".as_slice(),
        ),
    ] {
        assert!(has_non_test_token_delta(reviewed, current));
    }
}

#[test]
fn inconclusive_rust_is_rejected() {
    assert!(!has_non_test_token_delta(
        b"pub fn repair() { 1 }",
        b"pub fn repair() { \"unterminated"
    ));
}
