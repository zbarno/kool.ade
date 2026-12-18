use super::super::*;

#[test]
fn rejects_only_direct_forwarding_to_a_sibling_test() {
    let forwarding = "#[test]\nfn existing_case() { assert_eq!(1, 1); }\n#[test]\nfn alias_case() { /* explanation */ existing_case ( /* no args */ ) ; }";
    assert_eq!(
        test_source::test_function_evidence(forwarding, "alias_case"),
        test_source::TestFunctionEvidence::DirectTestForwarder
    );

    let no_semicolon =
        "#[test] fn existing_case() { assert!(true); } #[test] fn alias_case() { existing_case() }";
    assert_eq!(
        test_source::test_function_evidence(no_semicolon, "alias_case"),
        test_source::TestFunctionEvidence::DirectTestForwarder
    );

    let with_work = "#[test] fn existing_case() { assert!(true); } #[test] fn extended_case() { setup(); existing_case(); assert_eq!(1, 1); }";
    assert_eq!(
        test_source::test_function_evidence(with_work, "extended_case"),
        test_source::TestFunctionEvidence::Substantive
    );

    let same_name_helper_elsewhere =
        "#[test] fn scoped_case() { same_name(); } mod other { fn same_name() {} }";
    assert_eq!(
        test_source::test_function_evidence(same_name_helper_elsewhere, "scoped_case"),
        test_source::TestFunctionEvidence::Substantive
    );

    let same_module_helper = "fn local_helper() {} #[test] fn helper_case() { local_helper(); }";
    assert_eq!(
        test_source::test_function_evidence(same_module_helper, "helper_case"),
        test_source::TestFunctionEvidence::Substantive
    );

    let shared_parameterized_helper = "#[test] fn parameterized_case() { check_case(3); }";
    assert_eq!(
        test_source::test_function_evidence(shared_parameterized_helper, "parameterized_case"),
        test_source::TestFunctionEvidence::Substantive
    );

    let unicode_helper = "fn helper(){ let αβ = { 1 }; } #[test] fn cited(){ helper(); }";
    assert_eq!(
        test_source::test_function_evidence(unicode_helper, "cited"),
        test_source::TestFunctionEvidence::Substantive
    );

    let empty_sibling = "#[test] fn\n existing(){} #[test] fn\n alias(){existing()}";
    assert_eq!(
        test_source::test_function_evidence(empty_sibling, "alias"),
        test_source::TestFunctionEvidence::DirectTestForwarder
    );

    let no_space_module = "fn helper(){} #[test] fn cited(){helper()} #[cfg(test)]mod other { #[test] fn helper(){assert!(true)} }";
    assert_eq!(
        test_source::test_function_evidence(no_space_module, "cited"),
        test_source::TestFunctionEvidence::Substantive
    );

    let mut brace_dense = String::from("fn helper(){let _=");
    brace_dense.push_str(&"{".repeat(512));
    brace_dense.push('1');
    brace_dense.push_str(&"}".repeat(512));
    brace_dense.push_str(";} #[test] fn cited(){helper();}");
    assert_eq!(
        test_source::test_function_evidence(&brace_dense, "cited"),
        test_source::TestFunctionEvidence::Substantive
    );
}
