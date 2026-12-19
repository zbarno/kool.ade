use super::output_proves_test;

#[test]
fn ignores_blank_lines_while_matching_executed_test_output() {
    let output = "\ntest tests::regression ... ok\n";
    assert!(output_proves_test(output, false, "regression"));
}
