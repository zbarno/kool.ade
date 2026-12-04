use super::MAX_QMP_LINE_BYTES;
use std::{
    io::{self, BufRead, BufReader},
    os::{fd::AsRawFd, unix::net::UnixStream},
    time::Instant,
};

pub(super) fn read_json_line(
    reader: &mut BufReader<UnixStream>,
    deadline: Instant,
) -> io::Result<serde_json::Value> {
    let mut line = Vec::new();
    loop {
        if Instant::now() >= deadline {
            return Err(timed_out());
        }
        if reader.buffer().is_empty() {
            wait_readable(reader.get_ref(), deadline)?;
        }
        let chunk = match reader.fill_buf() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if chunk.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "QMP closed before returning a complete response",
            ));
        }
        let end = chunk.iter().position(|&byte| byte == b'\n');
        let count = end.map_or(chunk.len(), |offset| offset + 1);
        if line.len() + count > MAX_QMP_LINE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "QMP response exceeded the line limit",
            ));
        }
        line.extend_from_slice(&chunk[..count]);
        reader.consume(count);
        if end.is_some() {
            return serde_json::from_slice(&line).map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid QMP JSON: {error}"),
                )
            });
        }
    }
}

fn timed_out() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "QMP command deadline elapsed")
}

fn wait_readable(stream: &UnixStream, deadline: Instant) -> io::Result<()> {
    let mut fd = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(timed_out());
        }
        // Round up so the kernel can wait for the last fractional millisecond.
        let millis = remaining
            .as_nanos()
            .div_ceil(1_000_000)
            .min(i32::MAX as u128) as i32;
        // The borrowed stream outlives the single descriptor passed to poll.
        let ready = unsafe { libc::poll(&mut fd, 1, millis) };
        if ready > 0 {
            // A hangup may accompany the final bytes. Read those before deciding EOF.
            return Ok(());
        }
        if ready == 0 {
            return Err(timed_out());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, time::Duration};

    #[test]
    fn reads_final_frames_after_the_peer_has_closed() {
        let (client, mut server) = UnixStream::pair().unwrap();
        server.write_all(b"{\"id\":1}\n{\"id\":2}\n").unwrap();
        drop(server);
        let mut reader = BufReader::new(client);
        let deadline = Instant::now() + Duration::from_secs(2);
        for id in [1, 2] {
            assert_eq!(read_json_line(&mut reader, deadline).unwrap()["id"], id);
        }
        assert_eq!(
            read_json_line(&mut reader, deadline).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
