/// Poll 多路复用模型 (重新实现 - 不克隆 fd)
///
/// ## 原理
/// poll 是 select 的改进版：
/// - 使用 pollfd 数组而不是 fd_set 位图
/// - 没有最大文件描述符数量限制
/// - 事件和结果分离（输入 events，输出 revents）
///
/// ## 相比 select 的改进
/// - 突破了 1024 的限制
/// - 不需要每次重新设置要监听的 fd
/// - 使用数组而不是位图，更清晰
use std::collections::HashMap;
use std::io::{self, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::io::{AsRawFd, RawFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use clap::Parser;
use io_multiplexing::common::{set_nonblocking, DEFAULT_PORT};

// 使用 libc 的 poll
use libc::{poll, pollfd, POLLHUP, POLLIN};

#[derive(Parser, Debug)]
#[command(name = "03_poll")]
#[command(about = "Poll 多路复用模型")]
struct Args {
    #[arg(short, long, default_value_t = DEFAULT_PORT)]
    port: u16,

    #[arg(short, long)]
    verbose: bool,
}

fn main() -> std::io::Result<()> {
    let args = Args::parse();

    println!("==============================================");
    println!("  Poll 多路复用模型");
    println!("  模式: 单线程 + poll()");
    println!("==============================================");
    println!();
    println!("监听端口: {}", args.port);
    println!("无最大连接数限制（相比 select）");
    println!();

    let addr = format!("127.0.0.1:{}", args.port);
    let listener = TcpListener::bind(&addr)?;
    let listener_fd = listener.as_raw_fd();

    set_nonblocking(listener_fd, true)?;

    println!("✓ 服务器启动成功: {}", addr);
    println!("等待客户端连接...\n");

    let total_connections = Arc::new(AtomicU64::new(0));
    let total_requests = Arc::new(AtomicU64::new(0));

    let stats_connections = Arc::clone(&total_connections);
    let stats_requests = Arc::clone(&total_requests);

    thread::spawn(move || {
        let start = std::time::Instant::now();
        loop {
            thread::sleep(Duration::from_secs(5));
            let elapsed = start.elapsed().as_secs();
            let total = stats_connections.load(Ordering::Relaxed);
            let requests = stats_requests.load(Ordering::Relaxed);
            let qps = if elapsed > 0 { requests / elapsed } else { 0 };

            println!(
                "[{}s] 总连接: {}, 总请求: {}, QPS: {}",
                elapsed, total, requests, qps
            );
        }
    });

    let mut clients: HashMap<RawFd, ClientState> = HashMap::new();

    loop {
        // 构建 pollfd 数组 - 直接使用 RawFd，不克隆
        let mut poll_fds: Vec<pollfd> = Vec::with_capacity(clients.len() + 1);
        let mut fd_map: Vec<RawFd> = Vec::with_capacity(clients.len());

        // 添加 listener
        poll_fds.push(pollfd {
            fd: listener_fd,
            events: POLLIN,
            revents: 0,
        });

        // 添加所有客户端
        for &fd in clients.keys() {
            poll_fds.push(pollfd {
                fd,
                events: POLLIN,
                revents: 0,
            });
            fd_map.push(fd);
        }

        // 调用 poll（100ms 超时）
        let ret = unsafe { poll(poll_fds.as_mut_ptr(), poll_fds.len() as libc::nfds_t, 100) };

        if ret < 0 {
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(err);
            }
            continue;
        }

        if ret == 0 {
            continue;
        }

        // 检查 listener
        if poll_fds[0].revents & POLLIN != 0 {
            loop {
                match listener.accept() {
                    Ok((stream, addr)) => {
                        let fd = stream.as_raw_fd();
                        set_nonblocking(fd, true)?;

                        total_connections.fetch_add(1, Ordering::Relaxed);

                        if args.verbose {
                            println!("  [fd {}] 新连接: {}", fd, addr);
                        }

                        clients.insert(fd, ClientState::new(stream));
                    }
                    Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                        break;
                    }
                    Err(e) => {
                        eprintln!("接受连接错误: {}", e);
                        break;
                    }
                }
            }
        }

        // 检查客户端
        let mut to_remove = Vec::new();
        for i in 1..poll_fds.len() {
            if poll_fds[i].revents & (POLLIN | POLLHUP) != 0 {
                let fd = fd_map[i - 1];

                let should_close = match clients.get_mut(&fd) {
                    Some(client) => {
                        match handle_client_data(client, &total_requests, args.verbose) {
                            Ok(false) => false,
                            Ok(true) => true,
                            Err(e) => {
                                if args.verbose {
                                    eprintln!("  [fd {}] 错误: {}", fd, e);
                                }
                                true
                            }
                        }
                    }
                    None => false,
                };

                if should_close {
                    to_remove.push(fd);
                }
            }
        }

        for fd in to_remove {
            clients.remove(&fd);
            if args.verbose {
                println!("  [fd {}] 连接关闭", fd);
            }
        }
    }
}

struct ClientState {
    stream: TcpStream,
    buffer: Vec<u8>,
    line: String,
}

impl ClientState {
    fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            buffer: Vec::with_capacity(8192),
            line: String::with_capacity(1024),
        }
    }
}

fn handle_client_data(
    client: &mut ClientState,
    requests: &Arc<AtomicU64>,
    _verbose: bool,
) -> io::Result<bool> {
    use std::io::Read;

    let mut buf = [0u8; 8192];

    loop {
        match client.stream.read(&mut buf) {
            Ok(0) => return Ok(true),
            Ok(n) => {
                // 逐字节处理，遇到换行符就回显
                for &byte in &buf[..n] {
                    if byte == b'\n' {
                        client.line.push('\n');
                        client.stream.write_all(client.line.as_bytes())?;
                        client.stream.flush()?;
                        requests.fetch_add(1, Ordering::Relaxed);
                        client.line.clear();
                    } else {
                        client.line.push(byte as char);
                    }
                }
            }
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                return Ok(false);
            }
            Err(e) => return Err(e),
        }
    }
}
