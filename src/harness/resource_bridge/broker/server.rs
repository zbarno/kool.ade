mod cache_snapshot;
mod disconnect;
use cache_snapshot::prepare_cache_snapshot;

use super::super::{
    BrokerWireRequest, CacheSnapshotResponse, MAX_REQUEST_BYTES, ResourceResponse, write_json,
};
use super::BrokerContext;
use super::dependency_flow::{activity::store_dependency_request, prepare_request};
use std::{
    io::{self, BufRead, Read, Write},
    os::unix::net::UnixStream,
};

pub(super) fn serve(mut client: UnixStream, context: &BrokerContext<'_>) -> io::Result<()> {
    client.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    client.set_write_timeout(Some(std::time::Duration::from_secs(30)))?;
    let mut request = Vec::new();
    let read = std::io::BufReader::new(client.try_clone()?)
        .take(MAX_REQUEST_BYTES as u64 + 1)
        .read_until(b'\n', &mut request)?;
    if read == 0 || request.len() > MAX_REQUEST_BYTES {
        let mut pending = context
            .attention
            .lock()
            .map_err(|_| io::Error::other("Resource attention state is unavailable"))?;
        if pending.is_none() {
            *pending = Some("A resource request was empty or too large.".into());
        }
        drop(pending);
        return write_json(
            &mut client,
            &ResourceResponse {
                status: "rejected".into(),
                summary: "Resource request is empty or too large.".into(),
                content: None,
                path: None,
                dependency_request: None,
                dependency_result: None,
                preparation: None,
                bytes: 0,
            },
        );
    }
    let parsed = serde_json::from_slice::<BrokerWireRequest>(
        request.strip_suffix(b"\n").unwrap_or(&request),
    );
    let monitor = disconnect::ClientDisconnectMonitor::start(&client)?;
    let response = match parsed {
        Ok(BrokerWireRequest::CacheSnapshot(request)) => {
            let snapshot = prepare_cache_snapshot(context, &request).map_err(io::Error::other)?;
            let header = CacheSnapshotResponse {
                status: "snapshot".into(),
                cache_ref: snapshot.cache_ref.clone(),
                manifest: snapshot.manifest.clone(),
                archive_bytes: snapshot.archive.len(),
            };
            serde_json::to_writer(&mut client, &header)?;
            client.write_all(b"\n")?;
            client.write_all(&snapshot.archive)?;
            return client.flush();
        }
        Ok(BrokerWireRequest::Resource(request)) => {
            let started = std::time::Instant::now();
            let mut response = match prepare_request(context, &request, monitor.disconnected()) {
                Ok(response) => response,
                Err(error) => ResourceResponse {
                    status: "error".into(),
                    summary: format!("Resource request could not be completed: {error:#}"),
                    content: None,
                    path: None,
                    dependency_request: None,
                    dependency_result: None,
                    preparation: None,
                    bytes: 0,
                },
            };
            if let Some(dependency) = response.dependency_request.as_mut() {
                let preparation = dependency
                    .preparation
                    .get_or_insert_with(crate::harness::DependencyPreparationTelemetry::default);
                preparation.broker_duration_millis =
                    Some(started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
                response.preparation = Some(preparation.clone());
                response.dependency_result = response.preparation.clone();
            }
            response
        }
        Err(error) => ResourceResponse {
            status: "rejected".into(),
            summary: format!("Resource request was invalid: {error}"),
            content: None,
            path: None,
            dependency_request: None,
            dependency_result: None,
            preparation: None,
            bytes: 0,
        },
    };
    if let Some(request) = response.dependency_request.as_ref() {
        store_dependency_request(context, request);
        if request
            .preparation
            .as_ref()
            .and_then(|preparation| preparation.broker_duration_millis)
            .is_some()
        {
            let _ = context.progress.send(crate::harness::LiveProgress {
                activity: Some("Dependency preparation finished".into()),
                dependency_requests: vec![request.clone()],
                ..Default::default()
            });
        }
    }
    if response.status != "allowed"
        && response.status != "prepared"
        && let Ok(mut pending) = context.attention.lock()
        && pending.is_none()
    {
        *pending = Some(response.summary.clone());
    }
    drop(monitor);
    write_json(&mut client, &response)
}

#[cfg(test)]
#[path = "server/tests.rs"]
mod tests;
