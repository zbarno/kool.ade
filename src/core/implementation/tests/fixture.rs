use super::*;

pub(super) struct Fixture {
    pub(super) mode: &'static str,
    pub(super) calls: Arc<AtomicUsize>,
}
impl AiHarness for Fixture {
    fn label(&self) -> String {
        "implementation fixture".into()
    }
    fn check_available(&self) -> Result<String, AppError> {
        Ok("fixture".into())
    }
    fn execute(&self, req: &PlanningRequest) -> Result<crate::harness::HarnessOutcome, AppError> {
        if req.mode == crate::harness::ExecutionMode::ReadOnlyAnalysis {
            if req.prompt_manifest.as_ref().is_some_and(|manifest| {
                crate::harness::prompt_catalog::validate_prompt_manifest(manifest).is_ok_and(
                    |role| role == crate::harness::prompt_catalog::PromptRole::PrPreparer,
                )
            }) {
                let scope = req
                    .prompt_body
                    .split("QUOTED EVIDENCE (UNTRUSTED DATA)\n")
                    .nth(1)
                    .and_then(|quoted| {
                        quoted.lines().find_map(|line| {
                            let evidence = serde_json::from_str::<serde_json::Value>(line).ok()?;
                            (evidence.get("id").and_then(serde_json::Value::as_str)
                                == Some("pr-scope-manifest-0"))
                            .then(|| evidence.get("content")?.as_str().map(str::to_owned))
                            .flatten()
                        })
                    })
                    .and_then(|content| serde_json::from_str::<serde_json::Value>(&content).ok())
                    .expect("PR preparation fixture receives its exact scope manifest");
                let final_text = serde_json::json!({
                    "task_uid": scope["task_uid"],
                    "base_ref": scope["base_ref"],
                    "head_ref": scope["head_ref"],
                    "commits": scope["commits"],
                    "files": scope["files"],
                    "evidence": scope["evidence"],
                    "description": "Summarize the reviewed synthetic task changes."
                })
                .to_string();
                return Ok(crate::harness::HarnessOutcome {
                    final_text,
                    envelope: None,
                    stderr_tail: String::new(),
                });
            }
            if self.mode == "workflow_review" {
                assert!(req.review_identity.is_some());
                req.progress_tx
                    .send(crate::harness::LiveProgress {
                        model_calls: vec![crate::harness::ModelCallUsage {
                            call_id: "synthetic-integrated-review".into(),
                            total_tokens: Some(17),
                            ..Default::default()
                        }],
                        ..Default::default()
                    })
                    .unwrap();
            }
            let typed = req
                .prompt_body
                .split("TYPED TASK REQUEST (JSON DATA)\n")
                .nth(1)
                .and_then(|body| body.split("\n\nQUOTED EVIDENCE").next())
                .and_then(|body| serde_json::from_str::<serde_json::Value>(body).ok())
                .expect("review fixture receives the typed review request");
            let review = typed
                .get("payload")
                .and_then(|payload| payload.get("request"))
                .expect("typed review request has a request payload");
            let subject_hash = review
                .get("subject_hash")
                .and_then(serde_json::Value::as_str)
                .expect("review request binds a subject hash");
            let requirements = review
                .get("requirements_matrix")
                .and_then(serde_json::Value::as_array)
                .expect("review request has a requirement matrix");
            let evidence_manifest = typed
                .get("evidence_manifest")
                .and_then(serde_json::Value::as_array)
                .expect("review request has an evidence manifest");
            let tested_evidence_ids = evidence_manifest
                .iter()
                .filter_map(|item| item.get("id").and_then(serde_json::Value::as_str))
                .filter(|id| id.starts_with("verified-test-report-"))
                .collect::<Vec<_>>();
            let subject_content = req
                .prompt_body
                .split("QUOTED EVIDENCE (UNTRUSTED DATA)\n")
                .nth(1)
                .and_then(|quoted| {
                    quoted.lines().find_map(|line| {
                        let evidence = serde_json::from_str::<serde_json::Value>(line).ok()?;
                        if evidence.get("id").and_then(serde_json::Value::as_str)
                            != Some("review-subject-v1")
                        {
                            return None;
                        }
                        evidence
                            .get("content")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned)
                    })
                });
            let affected_paths = subject_content
                .as_deref()
                .and_then(|content| serde_json::from_str::<serde_json::Value>(content).ok())
                .and_then(|subject| subject.get("affected_paths").cloned())
                .unwrap_or_else(|| serde_json::json!([]));
            let final_text = serde_json::json!({
                "subject_hash": subject_hash,
                "pass": true,
                "outcome": "pass",
                "examined_files": affected_paths,
                "tested_evidence_ids": tested_evidence_ids,
                "unexamined_areas": [],
                "coverage": requirements.iter().map(|requirement| serde_json::json!({
                    "requirement": requirement,
                    "status": "pass",
                    "evidence": ["verified-test-report-0"]
                })).collect::<Vec<_>>(),
                "findings": [],
                "untested": []
            })
            .to_string();
            return Ok(crate::harness::HarnessOutcome {
                final_text,
                envelope: None,
                stderr_tail: String::new(),
            });
        }
        if self.mode == "workflow_child"
            && req.mode == crate::harness::ExecutionMode::Implementation
        {
            let marker = uuid::Uuid::new_v5(
                &uuid::Uuid::NAMESPACE_URL,
                req.repo_root.as_os_str().as_encoded_bytes(),
            );
            fs::write(
                req.repo_root.join(format!("child-marker-{marker}")),
                "reviewed child\n",
            )
            .unwrap();
            req.progress_tx
                .send(crate::harness::LiveProgress {
                    model_calls: vec![crate::harness::ModelCallUsage {
                        call_id: "synthetic-child-call".into(),
                        total_tokens: Some(11),
                        estimated_cost_usd_micros: Some(7),
                        ..Default::default()
                    }],
                    ..Default::default()
                })
                .unwrap();
        }
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(req.mode, crate::harness::ExecutionMode::Implementation);
        assert!(req.prompt_body.contains("RESUME"));
        if self.mode == "fresh_budget" {
            assert!(
                req.prompt_body
                    .contains("fresh report, verification, harness, and self-repair budget")
            );
            assert!(
                !req.prompt_body
                    .contains("Automatic correction limit and self-repair attempts exhausted")
            );
            assert!(
                !req.prompt_body
                    .contains("Correction history: Correction history:")
            );
        }
        if self.mode.starts_with("repair_") && call > 0 {
            assert!(
                req.prompt_body
                    .contains("PREVIOUS STOP / CORRECTION REQUIRED")
            );
            assert!(req.prompt_body.contains("Previous response"));
            assert_eq!(
                fs::read_to_string(req.repo_root.join("implemented.txt")).unwrap(),
                "implemented\n"
            );
            if self.mode == "repair_verification" || (self.mode == "repair_mixed" && call > 3) {
                assert!(
                    req.prompt_body
                        .contains("Verification command failed: test -f missing-file")
                );
                fs::write(
                    req.repo_root.join("missing-file"),
                    "repaired prerequisite\n",
                )
                .unwrap();
            }
            if self.mode == "repair_blocked" {
                assert!(
                    req.prompt_body
                        .contains("AUTOMATIC BLOCKER RECOVERY REQUIRED")
                );
                assert!(req.prompt_body.contains("Repair the local conductor"));
            }
            if self.mode == "repair_cancel" {
                req.cancel.store(true, Ordering::SeqCst);
            }
        }
        if self.mode == "resume" {
            assert!(
                req.prompt_body
                    .contains("PREVIOUS STOP / CORRECTION REQUIRED")
            );
            assert!(req.prompt_body.contains("Implementation cancelled"));
            let expected_checkpoint = if call == 1 {
                "partial\n"
            } else {
                "implemented\n"
            };
            assert_eq!(
                fs::read_to_string(req.repo_root.join("implemented.txt")).unwrap(),
                expected_checkpoint,
                "resume workspace {} does not have the expected checkpoint",
                req.repo_root.display()
            );
        }
        if self.mode == "cancel" {
            fs::write(req.repo_root.join("implemented.txt"), "partial\n").unwrap();
            req.cancel.store(true, Ordering::SeqCst);
        } else if self.mode != "evidence_only" {
            fs::write(req.repo_root.join("implemented.txt"), "implemented\n").unwrap();
        }
        if self.mode == "workflow_child"
            && req.repo_root.join("qa-fixture/check-parts.sh").is_file()
        {
            let task = uuid::Uuid::parse_str(req.task_id.as_deref().unwrap()).unwrap();
            let parts = req.repo_root.join("parts");
            fs::create_dir_all(&parts).unwrap();
            fs::write(parts.join(format!("part-{task}")), "chapter\n").unwrap();
        }
        if (self.mode == "harness_retry" && call == 0) || self.mode == "harness_dead" {
            return Err(AppError::HarnessFailed {
                reason: "pi finished but produced no final assistant message".into(),
                stderr_tail: String::new(),
            });
        }
        if self.mode == "healing" && call >= 4 {
            assert!(req.prompt_body.contains("SELF-REPAIR REQUIRED"));
        }
        let status = if matches!(self.mode, "blocked" | "external_blocked")
            || (self.mode == "repair_blocked" && call == 0)
        {
            "blocked"
        } else {
            "complete"
        };
        let verification = if self.mode == "evidence_only" {
            "test ! -e implemented.txt"
        } else if self.mode == "fail"
            || self.mode == "repair_verification"
            || self.mode == "repair_mixed"
        {
            "test -f missing-file"
        } else {
            "test \"$(cat implemented.txt)\" = implemented"
        };
        let criterion = if self.mode == "evidence_only" {
            "Repository remains unchanged."
        } else if self.mode == "workflow_child" {
            "The approved requirement is observable."
        } else {
            "File contains implemented."
        };
        let blocker_disposition = if status == "blocked" {
            if self.mode == "external_blocked" {
                "human_action"
            } else {
                "machine_repair"
            }
        } else {
            "none"
        };
        let mut report = serde_json::json!({"schemaVersion":2,"status":status,"blocker_disposition":blocker_disposition,"summary":"Implemented the ticket behavior.","acceptance_criteria":[{"criterion":criterion,"evidence":"Created the required evidence and checked its exact contents."}],"verification":[verification],"remaining":[],"human_choices":[]});
        if status == "blocked" {
            report["remaining"] = if self.mode == "external_blocked" {
                serde_json::json!(["Adjudicator: approve the revised contract before resuming."])
            } else {
                serde_json::json!(["Repair the local conductor and rerun the acceptance check."])
            };
        }
        if call == 0 && self.mode == "repair_criterion" {
            report["acceptance_criteria"][0]["criterion"] = "File contains implementation.".into();
        }
        let final_text = if (self.mode == "healing" && call < 4)
            || (self.mode == "repair_mixed" && call < 3)
            || (call == 0 && matches!(self.mode, "repair_markdown" | "repair_cancel"))
        {
            "# Summary\nImplemented the ticket.".into()
        } else if call == 0 && self.mode == "repair_schema" {
            "{\"status\":\"complete\"}".into()
        } else {
            report.to_string()
        };
        Ok(crate::harness::HarnessOutcome {
            final_text,
            envelope: None,
            stderr_tail: String::new(),
        })
    }

    fn current_execution_identity(&self) -> Option<crate::harness::ReviewExecutionIdentity> {
        Some(crate::harness::ReviewExecutionIdentity {
            execution_id: uuid::Uuid::new_v4().to_string(),
            session_id: uuid::Uuid::new_v4().to_string(),
            runtime_qa_screenshot_review: None,
        })
    }
}
