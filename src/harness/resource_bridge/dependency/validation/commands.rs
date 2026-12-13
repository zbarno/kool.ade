use crate::harness::DependencyKind;

mod go;
mod pip;
pub(crate) use go::safe_go_restore_command;
pub(crate) use pip::safe_pip_restore_command;

pub(crate) fn safe_cargo_restore_command(command: &str) -> bool {
    if command
        .chars()
        .any(|character| ";&|$`<>\\\n\r".contains(character))
    {
        return false;
    }
    let mut tokens = command.split_whitespace();
    if tokens.next() != Some("cargo") {
        return false;
    }
    let Some(mut operation) = tokens.next() else {
        return false;
    };
    let pinned_toolchain = operation == "+1.98.1";
    if pinned_toolchain {
        let Some(pinned_operation) = tokens.next() else {
            return false;
        };
        operation = pinned_operation;
    } else if operation.starts_with('+') {
        return false;
    }
    if !matches!(
        operation,
        "fetch" | "build" | "check" | "test" | "clippy" | "doc" | "bench"
    ) {
        return false;
    }
    let mut needs_value = false;
    let mut rustc_args = false;
    let mut filter_seen = false;
    let mut locked_seen = false;
    let mut filtered_switches_are_safe = true;
    for token in tokens {
        if rustc_args {
            if operation == "test" && !token.starts_with('-') {
                return false;
            }
            continue;
        }
        if token == "--" {
            rustc_args = true;
            continue;
        }
        if token == "--locked" {
            locked_seen = true;
        }
        if needs_value {
            if token.starts_with('-') {
                return false;
            }
            needs_value = false;
            continue;
        }
        if !token.starts_with('-') {
            let safe_test_filter =
                operation == "test" && locked_seen && !filter_seen && valid_test_filter(token);
            if !safe_test_filter {
                return false;
            }
            filter_seen = true;
            continue;
        }
        if operation == "test"
            && !matches!(
                token,
                "--locked"
                    | "--offline"
                    | "--lib"
                    | "--bins"
                    | "--tests"
                    | "--benches"
                    | "--examples"
                    | "--all-targets"
                    | "--no-run"
                    | "--ignored"
                    | "--include-ignored"
                    | "--exact"
                    | "--nocapture"
                    | "--quiet"
            )
        {
            filtered_switches_are_safe = false;
        }
        if matches!(
            token,
            "-p" | "--package" | "--features" | "-F" | "--exclude"
        ) {
            needs_value = true;
            continue;
        }
        if token == "--config"
            || token.starts_with("--config=")
            || token == "--registry"
            || token.starts_with("--registry=")
            || token == "--manifest-path"
            || token.starts_with("--manifest-path=")
            || token == "--target-dir"
            || token.starts_with("--target-dir=")
        {
            return false;
        }
    }
    !needs_value
        && (!pinned_toolchain || locked_seen)
        && (!filter_seen || filtered_switches_are_safe)
}

fn valid_test_filter(filter: &str) -> bool {
    filter.split("::").all(|segment| {
        !segment.is_empty()
            && segment
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    })
}

#[cfg(test)]
mod cargo_tests;

pub(crate) fn command_mentions_package(command: &str, package: &str) -> bool {
    command.split_whitespace().any(|token| {
        let token = token.trim_matches(['\'', '"', '`', ',', ';']);
        token == package
            || token
                .strip_prefix(package)
                .is_some_and(|suffix| suffix.starts_with('@'))
    })
}

pub(crate) fn safe_npm_add_command(
    command: &str,
    package: &str,
    version: &str,
    requested_registry: Option<&url::Url>,
    kind: DependencyKind,
) -> bool {
    if command
        .chars()
        .any(|character| ";&|$`<>\\\n\r".contains(character))
    {
        return false;
    }
    let mut tokens = command.split_whitespace();
    if tokens.next() != Some("npm") || !matches!(tokens.next(), Some("install" | "i")) {
        return false;
    }
    let mut package_count = 0;
    let mut registry_seen = false;
    let mut save_dev = false;
    let mut save_prod = false;
    for raw in tokens {
        let token = raw.trim_matches(['\'', '"']);
        match token {
            "--save-dev" | "-D" => {
                save_dev = true;
                continue;
            }
            "--save-prod" => {
                save_prod = true;
                continue;
            }
            "--save-exact" => continue,
            _ => {}
        }
        if let Some(registry) = token
            .strip_prefix("--registry=")
            .map(|registry| registry.trim_matches(['\'', '"']))
        {
            let Some(requested_registry) = requested_registry else {
                return false;
            };
            let Ok(registry) = url::Url::parse(registry) else {
                return false;
            };
            if registry_seen || registry != *requested_registry {
                return false;
            }
            registry_seen = true;
            continue;
        }
        let matches_requested = if token == package {
            version == "latest"
        } else {
            token
                .strip_prefix(package)
                .and_then(|suffix| suffix.strip_prefix('@'))
                == Some(version)
        };
        if !matches_requested {
            return false;
        }
        package_count += 1;
    }
    let scope_matches = match kind {
        DependencyKind::DevelopmentDependency => save_dev && !save_prod,
        DependencyKind::NewProjectDependency => !save_dev,
        _ => false,
    };
    package_count == 1
        && scope_matches
        && requested_registry.is_some_and(|registry| {
            registry.host_str() == Some("registry.npmjs.org") || registry_seen
        })
}

pub(crate) fn safe_npm_restore_command(
    command: &str,
    requested_registry: Option<&url::Url>,
) -> bool {
    if command
        .chars()
        .any(|character| ";&|$`<>\\\n\r".contains(character))
    {
        return false;
    }
    let mut tokens = command.split_whitespace();
    if tokens.next() != Some("npm") || !matches!(tokens.next(), Some("ci" | "install" | "i")) {
        return false;
    }
    let mut registry_seen = false;
    for token in tokens {
        if let Some(value) = token.strip_prefix("--registry=") {
            let Some(requested_registry) = requested_registry else {
                return false;
            };
            let Ok(registry) = url::Url::parse(value.trim_matches(['\'', '"'])) else {
                return false;
            };
            if registry_seen || registry != *requested_registry {
                return false;
            }
            registry_seen = true;
            continue;
        }
        if !matches!(
            token,
            "--ignore-scripts"
                | "--no-audit"
                | "--no-fund"
                | "--offline"
                | "--prefer-offline"
                | "--strict-peer-deps"
                | "--legacy-peer-deps"
                | "--include=dev"
                | "--include=optional"
                | "--omit=optional"
                | "--omit=dev"
        ) {
            return false;
        }
    }
    let custom_registry = requested_registry
        .is_some_and(|registry| registry.host_str() != Some("registry.npmjs.org"));
    !custom_registry || registry_seen
}

pub(crate) fn valid_package_identity(package: &str) -> bool {
    if package.is_empty() || package.len() > 214 {
        return false;
    }
    let valid_component = |component: &str| {
        !component.is_empty()
            && !component
                .chars()
                .next()
                .is_some_and(|character| matches!(character, '.' | '_' | '-'))
            && !component.ends_with('.')
            && component.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(&byte)
            })
    };
    if let Some(scoped) = package.strip_prefix('@') {
        let Some((scope, name)) = scoped.split_once('/') else {
            return false;
        };
        !name.contains('/') && valid_component(scope) && valid_component(name)
    } else {
        !package.contains('/') && valid_component(package)
    }
}

pub(crate) fn system_install_packages(
    command: &str,
    primary_package: &str,
    version: Option<&str>,
) -> Option<Vec<String>> {
    let tokens = command.split_ascii_whitespace().collect::<Vec<_>>();
    if tokens.len() < 3
        || tokens.len() > 20
        || !matches!(tokens[0], "apt" | "apt-get")
        || tokens[1] != "install"
    {
        return None;
    }
    let mut packages = Vec::new();
    for token in tokens[2..]
        .iter()
        .copied()
        .filter(|token| *token != "-y" && *token != "--yes")
    {
        let (name, exact_version) = token.split_once('=').unwrap_or((token, ""));
        if name.is_empty()
            || name.len() > 128
            || !name.as_bytes()[0].is_ascii_lowercase()
            || !name.bytes().all(|byte| {
                byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || matches!(byte, b'+' | b'.' | b'-')
            })
            || (token.contains('=')
                && (exact_version.is_empty()
                    || !exact_version.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric()
                            || matches!(byte, b'.' | b'+' | b'~' | b'-' | b':')
                    })))
        {
            return None;
        }
        packages.push(name.to_owned());
    }
    if packages.is_empty()
        || packages.len() > 16
        || packages.first().map(String::as_str) != Some(primary_package)
        || packages.windows(2).any(|pair| pair[0] >= pair[1])
        || (version.is_some() && packages.len() != 1)
        || version.is_some_and(|version| {
            !tokens
                .iter()
                .any(|token| token.ends_with(&format!("={version}")))
        })
        || (version.is_none() && tokens.iter().any(|token| token.contains('=')))
    {
        return None;
    }
    Some(packages)
}

pub(crate) fn valid_version(version: &str) -> bool {
    !version.trim().is_empty()
        && version.len() <= 128
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "*^~<>=.|+- ".contains(c))
}

pub(crate) fn valid_exact_version(version: &str) -> bool {
    version.contains('.')
        && !version.chars().any(|c| "*^~<>=| ".contains(c))
        && valid_version(version)
}
