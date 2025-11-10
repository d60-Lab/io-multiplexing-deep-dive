/// 统一的测试协议
///
/// 协议格式：简单的 echo 协议
/// - 客户端发送：一行文本（以 \n 结尾）
/// - 服务端响应：原样返回
///
/// 性能测试消息格式：
/// - "PING\n" -> "PONG\n"
/// - 用于测量延迟和吞吐量
use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// 默认测试端口
pub const DEFAULT_PORT: u16 = 8080;

/// 默认缓冲区大小
pub const BUFFER_SIZE: usize = 8192;

/// 测试消息
pub const PING_MSG: &[u8] = b"PING\n";
pub const PONG_MSG: &[u8] = b"PONG\n";

/// 处理单个客户端连接的 echo 逻辑
pub fn handle_echo_connection<R: BufRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
) -> io::Result<usize> {
    let mut requests = 0;
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            // EOF - 客户端关闭连接
            break;
        }

        // Echo back
        writer.write_all(line.as_bytes())?;
        writer.flush()?;
        requests += 1;
    }

    Ok(requests)
}

/// 客户端发送一次请求并等待响应
pub fn send_request(stream: &mut TcpStream) -> io::Result<Duration> {
    let start = Instant::now();

    stream.write_all(PING_MSG)?;
    stream.flush()?;

    let mut reader = BufReader::new(stream.try_clone()?);
    let mut response = String::new();
    reader.read_line(&mut response)?;

    if response.as_bytes() != PONG_MSG {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid response",
        ));
    }

    Ok(start.elapsed())
}

/// 设置 socket 为非阻塞模式
pub fn set_nonblocking(fd: i32, nonblocking: bool) -> io::Result<()> {
    use nix::fcntl::{fcntl, FcntlArg, OFlag};

    let flags =
        fcntl(fd, FcntlArg::F_GETFL).map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;

    let mut flags = OFlag::from_bits_truncate(flags);

    if nonblocking {
        flags.insert(OFlag::O_NONBLOCK);
    } else {
        flags.remove(OFlag::O_NONBLOCK);
    }

    fcntl(fd, FcntlArg::F_SETFL(flags)).map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn test_handle_echo() {
        let input = b"hello\nworld\n";
        let mut reader = BufReader::new(Cursor::new(input));
        let mut output = Vec::new();

        let requests = handle_echo_connection(&mut reader, &mut output).unwrap();

        assert_eq!(requests, 2);
        assert_eq!(output, input);
    }
}
