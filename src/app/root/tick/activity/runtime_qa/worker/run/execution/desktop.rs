pub(in crate::app::root::tick::activity::runtime_qa) fn desktop_artifact_executable(
    working_directory: &str,
    executable_id: &str,
    artifact_paths: &[String],
) -> Result<String, String> {
    let path_executable = crate::project_runtime::is_target_relative_executable_path(executable_id);
    let expected_path = if path_executable {
        let joined = std::path::Path::new(working_directory).join(executable_id);
        joined
            .components()
            .filter_map(|component| match component {
                std::path::Component::Normal(part) => Some(part.to_str()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .map(|parts| parts.join("/"))
            .ok_or_else(|| "desktop executable path is not workspace-relative".to_owned())?
    } else {
        executable_id.to_owned()
    };
    let matches = artifact_paths
        .iter()
        .filter(|path| {
            if path_executable {
                path.as_str() == expected_path
            } else {
                std::path::Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    == Some(expected_path.as_str())
            }
        })
        .collect::<Vec<_>>();
    if matches.len() != 1 {
        return Err(
            "desktop start executable is not uniquely present in the receipt-approved artifact set"
                .into(),
        );
    }
    Ok(format!("/workspace/{}", matches[0]))
}

pub(crate) struct LargeDesktopElfInputEligibility<'a> {
    pub execution_target: crate::runtime_qa::QaExecutionTargetV1,
    pub workflow_subject_is_none: bool,
    pub runtime_image_profile: Option<crate::execution::docker::images::RuntimeProfile>,
    pub request_fixture_ref: Option<&'a str>,
    pub surface: crate::project_runtime::AppSurface,
    pub fixture_ref: Option<&'a str>,
    pub platforms: &'a [crate::runtime_qa::QaPlatform],
    pub working_directory: &'a str,
    pub executable_id: &'a str,
    pub artifact_paths: &'a [String],
}

pub(crate) fn allows_large_desktop_elf_input(
    eligibility: LargeDesktopElfInputEligibility<'_>,
) -> bool {
    eligibility.execution_target == crate::runtime_qa::QaExecutionTargetV1::IsolatedContainer
        && eligibility.workflow_subject_is_none
        && eligibility.runtime_image_profile
            == Some(crate::execution::docker::images::RuntimeProfile::DesktopQa)
        && eligibility.surface == crate::project_runtime::AppSurface::LinuxDesktop
        && matches!(
            (eligibility.request_fixture_ref, eligibility.fixture_ref),
            (None, None)
                | (
                    Some(crate::runtime_qa::desktop_git_fixture::EMPTY_OFFLINE_REFERENCE),
                    None | Some(crate::runtime_qa::desktop_git_fixture::EMPTY_OFFLINE_REFERENCE)
                )
        )
        && eligibility.platforms == [crate::runtime_qa::QaPlatform::LinuxDesktop]
        && eligibility.artifact_paths.len() == 1
        && desktop_artifact_executable(
            eligibility.working_directory,
            eligibility.executable_id,
            eligibility.artifact_paths,
        )
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::{
        LargeDesktopElfInputEligibility, allows_large_desktop_elf_input,
        desktop_artifact_executable,
    };

    #[test]
    fn desktop_target_path_selects_exact_receipt_approved_executable() {
        let artifacts = vec![
            "apps/web/dist/app".to_owned(),
            "apps/other/dist/app".to_owned(),
        ];
        assert_eq!(
            desktop_artifact_executable("apps/web", "dist/app", &artifacts).unwrap(),
            "/workspace/apps/web/dist/app"
        );
        assert!(desktop_artifact_executable("apps/missing", "dist/app", &artifacts).is_err());
    }

    #[test]
    fn desktop_target_logical_tool_keeps_unique_artifact_name_compatibility() {
        let artifacts = vec!["apps/web/dist/approved-app".to_owned()];
        assert_eq!(
            desktop_artifact_executable("apps/web", "approved-app", &artifacts).unwrap(),
            "/workspace/apps/web/dist/approved-app"
        );
    }

    #[test]
    fn large_input_budget_is_available_for_single_desktop_target_with_matching_empty_fixture() {
        use crate::{execution::docker::images::RuntimeProfile, runtime_qa::QaExecutionTargetV1};
        use crate::{project_runtime::AppSurface, runtime_qa::QaPlatform};

        let artifacts = vec!["apps/desktop/bin/app".to_owned()];
        let eligible = || {
            allows_large_desktop_elf_input(LargeDesktopElfInputEligibility {
                execution_target: QaExecutionTargetV1::IsolatedContainer,
                workflow_subject_is_none: true,
                runtime_image_profile: Some(RuntimeProfile::DesktopQa),
                request_fixture_ref: None,
                surface: AppSurface::LinuxDesktop,
                fixture_ref: None,
                platforms: &[QaPlatform::LinuxDesktop],
                working_directory: "apps/desktop",
                executable_id: "bin/app",
                artifact_paths: &artifacts,
            })
        };
        assert!(eligible());
        const { assert!(crate::runtime_qa::MAX_VERIFIED_DESKTOP_EXECUTABLE_BYTES >= 320 * 1024 * 1024) };
        let rejected = |eligibility: LargeDesktopElfInputEligibility<'_>| {
            !allows_large_desktop_elf_input(eligibility)
        };
        let base = || LargeDesktopElfInputEligibility {
            execution_target: QaExecutionTargetV1::IsolatedContainer,
            workflow_subject_is_none: true,
            runtime_image_profile: Some(RuntimeProfile::DesktopQa),
            request_fixture_ref: None,
            surface: AppSurface::LinuxDesktop,
            fixture_ref: None,
            platforms: &[QaPlatform::LinuxDesktop],
            working_directory: "apps/desktop",
            executable_id: "bin/app",
            artifact_paths: &artifacts,
        };
        assert!(rejected(LargeDesktopElfInputEligibility {
            fixture_ref: Some("fixture"),
            ..base()
        }));
        assert!(allows_large_desktop_elf_input(
            LargeDesktopElfInputEligibility {
                request_fixture_ref: Some(
                    crate::runtime_qa::desktop_git_fixture::EMPTY_OFFLINE_REFERENCE,
                ),
                ..base()
            }
        ));
        assert!(allows_large_desktop_elf_input(
            LargeDesktopElfInputEligibility {
                request_fixture_ref: Some(
                    crate::runtime_qa::desktop_git_fixture::EMPTY_OFFLINE_REFERENCE,
                ),
                fixture_ref: Some(crate::runtime_qa::desktop_git_fixture::EMPTY_OFFLINE_REFERENCE),
                ..base()
            }
        ));
        assert!(rejected(LargeDesktopElfInputEligibility {
            fixture_ref: Some(crate::runtime_qa::desktop_git_fixture::EMPTY_OFFLINE_REFERENCE),
            ..base()
        }));
        assert!(rejected(LargeDesktopElfInputEligibility {
            request_fixture_ref: Some(
                crate::runtime_qa::desktop_git_fixture::EMPTY_OFFLINE_REFERENCE,
            ),
            fixture_ref: Some("target-fixture"),
            ..base()
        }));
        assert!(rejected(LargeDesktopElfInputEligibility {
            runtime_image_profile: Some(RuntimeProfile::BrowserQa),
            ..base()
        }));
        assert!(rejected(LargeDesktopElfInputEligibility {
            request_fixture_ref: Some("fixture"),
            ..base()
        }));
        let multiple_artifacts = [artifacts[0].clone(), "another/file".into()];
        assert!(!allows_large_desktop_elf_input(
            LargeDesktopElfInputEligibility {
                artifact_paths: &multiple_artifacts,
                ..base()
            }
        ));
        assert!(rejected(LargeDesktopElfInputEligibility {
            execution_target: QaExecutionTargetV1::ComputerUseGuest,
            ..base()
        }));
        assert!(rejected(LargeDesktopElfInputEligibility {
            workflow_subject_is_none: false,
            ..base()
        }));
    }
}
