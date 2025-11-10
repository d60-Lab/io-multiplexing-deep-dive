use clap::Parser;
use nix::sys::event::{kevent, kqueue, EventFilter, EventFlag, FilterFlag, KEvent};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::io::{AsRawFd, RawFd};
use std::time::Duration;

#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
struct Args {
    #[arg(short, long, default_value = "127.0.0.1:8087")]
    addr: String,
    #[arg(long, default_value_t = 1000, help = "每个请求模拟处理延迟(毫秒)")]
    delay_ms: u64,
    #[arg(long, default_value_t = false, help = "是否打印详细处理日志")]
    verbose: bool,
}

fn handle_client_request(
    stream: &mut TcpStream,
    delay: Duration,
    verbose: bool,
) -> std::io::Result<bool> {
    let mut buffer = [0; 1024];

    match stream.read(&mut buffer) {
        Ok(0) => Ok(false), // 连接关闭
        Ok(n) => {
            // 模拟真实业务处理延迟：数据库查询、文件IO等（会阻塞事件循环）
            if verbose {
                println!(
                    "[debug] 开始处理请求 ({}字节), 模拟延迟: {}ms",
                    n,
                    delay.as_millis()
                );
            }
            std::thread::sleep(delay); // ← 关键：可配置延迟

            if stream.write_all(&buffer[..n]).is_err() {
                return Ok(false);
            }
            if verbose {
                println!("[debug] 响应发送完成");
            }
            Ok(true)
        }
        Err(e) => {
            if e.kind() == std::io::ErrorKind::WouldBlock {
                Ok(true)
            } else {
                Err(e)
            }
        }
    }
}

fn main() -> std::io::Result<()> {
    let args = Args::parse();
    let delay_duration = Duration::from_millis(args.delay_ms);

    let listener = TcpListener::bind(&args.addr)?;
    listener.set_nonblocking(true)?; // 确保后续 accept 循环不会阻塞事件循环
    let listener_fd = listener.as_raw_fd();

    println!("真实场景 kqueue 服务器监听: {}", args.addr);
    println!(
        "注意：每个请求处理需要 {}ms 延迟 (模拟真实业务). verbose={}",
        args.delay_ms, args.verbose
    );
    println!(
        "警告：当前实现在事件循环内直接 sleep，会导致在高并发下事件分发被完全阻塞，用于演示错误实践。"
    );

    let kq = kqueue().map_err(|e| std::io::Error::from_raw_os_error(e as i32))?;
    let mut clients: HashMap<RawFd, TcpStream> = HashMap::new();

    // 注册监听 socket 到 kqueue
    let mut event = KEvent::new(
        listener_fd as usize,
        EventFilter::EVFILT_READ,
        EventFlag::EV_ADD | EventFlag::EV_ENABLE,
        FilterFlag::empty(),
        0,
        0,
    );

    kevent(&kq, &[event], &mut [], 0).map_err(|e| std::io::Error::from_raw_os_error(e as i32))?;

    let mut events = vec![
        KEvent::new(
            0,
            EventFilter::EVFILT_READ,
            EventFlag::empty(),
            FilterFlag::empty(),
            0,
            0
        );
        1024
    ];

    loop {
        let nev = match kevent(&kq, &[], &mut events, 0) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("kevent错误: {}", e);
                continue;
            }
        };

        for i in 0..nev {
            let event = &events[i];
            let fd = event.ident() as RawFd;

            if fd == listener_fd {
                // 新连接（非阻塞 accept 循环）
                loop {
                    match listener.accept() {
                        Ok((stream, addr)) => {
                            println!("新连接: {}", addr);
                            stream.set_nonblocking(true)?; // 保证后续不会在 read 上卡死
                            let client_fd = stream.as_raw_fd();

                            let mut client_event = KEvent::new(
                                client_fd as usize,
                                EventFilter::EVFILT_READ,
                                EventFlag::EV_ADD | EventFlag::EV_ENABLE,
                                FilterFlag::empty(),
                                0,
                                0,
                            );

                            kevent(&kq, &[client_event], &mut [], 0)
                                .map_err(|e| std::io::Error::from_raw_os_error(e as i32))?;
                            clients.insert(client_fd, stream);
                        }
                        Err(e) => {
                            if e.kind() == std::io::ErrorKind::WouldBlock {
                                break;
                            }
                            eprintln!("接受连接失败: {}", e);
                            break;
                        }
                    }
                }
            } else {
                // 客户端请求 - 仍在事件循环中 sleep() 用于演示阻塞带来的整体停顿
                if let Some(mut stream) = clients.get_mut(&fd) {
                    match handle_client_request(&mut stream, delay_duration, args.verbose) {
                        Ok(false) => {
                            // 连接关闭
                            let mut delete_event = KEvent::new(
                                fd as usize,
                                EventFilter::EVFILT_READ,
                                EventFlag::EV_DELETE,
                                FilterFlag::empty(),
                                0,
                                0,
                            );
                            kevent(&kq, &[delete_event], &mut [], 0).ok();
                            clients.remove(&fd);
                        }
                        Ok(true) => {
                            // 正常继续
                        }
                        Err(e) => {
                            eprintln!("处理请求失败: {}", e);
                            let mut delete_event = KEvent::new(
                                fd as usize,
                                EventFilter::EVFILT_READ,
                                EventFlag::EV_DELETE,
                                FilterFlag::empty(),
                                0,
                                0,
                            );
                            kevent(&kq, &[delete_event], &mut [], 0).ok();
                            clients.remove(&fd);
                        }
                    }
                }
            }
        }
    }
}
