Inputs: role, feature_uid, optional task_uid, original_goal, approved_spec_ref/hash, decision_refs, evidence_manifest, execution_policy_ref, output_schema_version, approved_requirements, and verified_implementation_refs.

Return `SpecDeltaV1` JSON using the exact seven-field delta contract and enum values in the system instructions. Copy requirement IDs, evidence IDs, and follow-up task IDs exactly from the supplied inputs. Evidence IDs refer to individual manifest items; review all chunks for a source before making a claim. Verified implementation references must resolve to evidence IDs.
