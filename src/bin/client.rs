/// 统一的压测客户端
///
/// 使用线程池 + 每线程多连接的方式支持大量并发连接
use std::io::Write;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use clap::Parser;
use io_multiplexing::common::{LatencyCollector, Metrics, DEFAULT_PORT, PING_MSG};

#[derive(Parser, Debug)]
#[command(name = "client")]
#[command(about = "IO 多路复用性能测试客户端")]
struct Args {
    /// 服务器地址
    #[arg(short, long, default_value = "127.0.0.1")]
    host: String,

    /// 服务器端口
    #[arg(short, long, default_value_t = DEFAULT_PORT)]
    port: u16,

    /// 并发连接数
    #[arg(short, long, default_value_t = 100)]
    connections: usize,

    /// 测试时长（秒）
    #[arg(short = 'd', long, default_value_t = 30)]
    duration: u64,

    /// 每个连接的请求速率（req/s，0 表示无限制）
    #[arg(short, long, default_value_t = 0)]
    rate: u64,

    /// 是否收集延迟统计
    #[arg(short = 'l', long)]
    latency: bool,

    /// 输出 JSON 报告
    #[arg(short = 'o', long)]
    output: Option<String>,

    /// 服务器类型标识
    #[arg(long, default_value = "unknown")]
    server_type: String,

    /// 工作线程数（默认为 CPU 核心数）
    #[arg(short = 'w', long)]
    workers: Option<usize>,
}

fn main() -> std::io::Result<()> {
    let args = Args::parse();

    // 确定工作线程数
    let num_workers = args.workers.unwrap_or_else(num_cpus::get);

    println!("==============================================");
    println!("  IO 多路复用性能测试");
    println!("==============================================");
    println!();
    println!("目标服务器: {}:{}", args.host, args.port);
    println!("并发连接数: {}", args.connections);
    println!("工作线程数: {}", num_workers);
    println!("测试时长: {}s", args.duration);
    if args.rate > 0 {
        println!("请求速率: {} req/s (每连接)", args.rate);
    } else {
        println!("请求速率: 无限制");
    }
    println!();

    // 先测试连接
    println!("测试连接...");
    match TcpStream::connect(format!("{}:{}", args.host, args.port)) {
        Ok(_) => println!("✓ 连接成功\n"),
        Err(e) => {
            eprintln!("✗ 连接失败: {}", e);
            std::process::exit(1);
        }
    }

    println!("开始压测...\n");

    // 统计信息
    let total_requests = Arc::new(AtomicU64::new(0));
    let failed_requests = Arc::new(AtomicU64::new(0));
    let running = Arc::new(AtomicBool::new(true));
    let latency_collector = if args.latency {
        Some(Arc::new(std::sync::Mutex::new(LatencyCollector::new())))
    } else {
        None
    };

    let start_time = Instant::now();
    let mut handles = vec![];

    // 计算每个线程应该处理多少连接
    let connections_per_worker = (args.connections + num_workers - 1) / num_workers;

    // 启动工作线程（每个线程处理多个连接）
    for worker_id in 0..num_workers {
        let start_conn = worker_id * connections_per_worker;
        let end_conn = std::cmp::min(start_conn + connections_per_worker, args.connections);

        if start_conn >= args.connections {
            break;
        }

        let num_connections = end_conn - start_conn;
        let addr = format!("{}:{}", args.host, args.port);
        let running = Arc::clone(&running);
        let total = Arc::clone(&total_requests);
        let failed = Arc::clone(&failed_requests);
        let collector = latency_collector.as_ref().map(Arc::clone);
        let rate = args.rate;
        let collect_latency = args.latency;

        let handle = thread::spawn(move || {
            if let Err(e) = run_worker(
                worker_id,
                num_connections,
                &addr,
                &running,
                &total,
                &failed,
                collector,
                rate,
                collect_latency,
            ) {
                eprintln!("工作线程 {} 错误: {}", worker_id, e);
            }
        });

        handles.push(handle);
    }

    // 定时打印进度
    let progress_running = Arc::clone(&running);
    let progress_total = Arc::clone(&total_requests);
    let progress_failed = Arc::clone(&failed_requests);
    let progress_connections = args.connections;

    let progress_handle = thread::spawn(move || {
        let mut last_requests = 0;
        let mut interval = 0;

        while progress_running.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_secs(5));
            interval += 5;

            let current = progress_total.load(Ordering::Relaxed);
            let failed = progress_failed.load(Ordering::Relaxed);
            let delta = current - last_requests;
            let qps = delta / 5;

            println!(
                "[{}s] 请求: {}, 失败: {}, QPS: {}, 活跃连接: {}",
                interval, current, failed, qps, progress_connections
            );

            last_requests = current;
        }
    });

    // 等待测试时长
    thread::sleep(Duration::from_secs(args.duration));

    // 停止所有客户端
    println!("\n停止测试...");
    running.store(false, Ordering::Relaxed);

    // 等待所有线程结束
    for handle in handles {
        let _ = handle.join();
    }
    let _ = progress_handle.join();

    let elapsed = start_time.elapsed();
    let total = total_requests.load(Ordering::Relaxed);
    let failed = failed_requests.load(Ordering::Relaxed);

    // 计算延迟统计
    let (p50, p90, p99, avg, max) = if let Some(collector) = latency_collector {
        let mut collector = collector.lock().unwrap();
        collector.calculate()
    } else {
        (0.0, 0.0, 0.0, 0.0, 0.0)
    };

    // 生成报告
    let metrics = Metrics {
        server_type: args.server_type.clone(),
        duration: elapsed,
        total_requests: total,
        total_connections: args.connections as u64,
        concurrent_connections: args.connections as u64,
        qps: total as f64 / elapsed.as_secs_f64(),
        latency_p50: p50,
        latency_p90: p90,
        latency_p99: p99,
        latency_avg: avg,
        latency_max: max,
        failed_requests: failed,
    };

    metrics.print_report();

    // 保存 JSON 报告
    if let Some(path) = args.output {
        metrics.save_json(&path)?;
        println!("\n✓ 报告已保存到: {}", path);
    }

    Ok(())
}

/// 工作线程：管理多个连接
fn run_worker(
    worker_id: usize,
    num_connections: usize,
    addr: &str,
    running: &Arc<AtomicBool>,
    total_requests: &Arc<AtomicU64>,
    failed_requests: &Arc<AtomicU64>,
    latency_collector: Option<Arc<std::sync::Mutex<LatencyCollector>>>,
    rate: u64,
    collect_latency: bool,
) -> std::io::Result<()> {
    // 为这个 worker 创建所有连接
    let mut connections = Vec::new();

    for i in 0..num_connections {
        match TcpStream::connect(addr) {
            Ok(stream) => {
                stream.set_nodelay(true)?;
                // 不克隆 fd！直接存储 stream 和独立的缓冲区
                connections.push((stream, Vec::<u8>::with_capacity(8192), String::new()));
            }
            Err(e) => {
                eprintln!("工作线程 {} 连接 {} 失败: {}", worker_id, i, e);
                failed_requests.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    if connections.is_empty() {
        return Ok(());
    }

    // 计算每个请求的间隔
    let interval = if rate > 0 {
        Some(Duration::from_micros(1_000_000 / rate))
    } else {
        None
    };

    // 轮询所有连接发送请求
    let mut conn_index = 0;
    while running.load(Ordering::Relaxed) {
        if connections.is_empty() {
            break;
        }

        let (stream, _buffer, line) = &mut connections[conn_index];

        let start = if collect_latency {
            Some(Instant::now())
        } else {
            None
        };

        // 发送请求
        let mut failed = false;
        match stream.write_all(PING_MSG) {
            Ok(_) => {
                if let Err(_) = stream.flush() {
                    failed = true;
                }
            }
            Err(_) => {
                failed = true;
            }
        }

        if !failed {
            // 接收响应 - 使用 BufReader 直接从 stream 读取
            use std::io::Read;
            let mut buf = [0u8; 8192];
            line.clear();

            match stream.read(&mut buf) {
                Ok(0) => {
                    // EOF
                    failed = true;
                }
                Ok(n) => {
                    // 查找换行符
                    let mut found_newline = false;
                    for &byte in &buf[..n] {
                        line.push(byte as char);
                        if byte == b'\n' {
                            found_newline = true;
                            break;
                        }
                    }

                    if found_newline {
                        // Echo 协议：收到完整的行
                        total_requests.fetch_add(1, Ordering::Relaxed);

                        // 记录延迟
                        if let (Some(start), Some(ref collector)) = (start, &latency_collector) {
                            let latency = start.elapsed();
                            collector.lock().unwrap().record(latency);
                        }
                    }
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    // 暂时没有数据，继续
                }
                Err(_) => {
                    failed = true;
                }
            }
        }

        if failed {
            failed_requests.fetch_add(1, Ordering::Relaxed);
            // 移除失败的连接
            connections.swap_remove(conn_index);
            if !connections.is_empty() && conn_index >= connections.len() {
                conn_index = 0;
            }
            continue;
        }

        // 移动到下一个连接（轮询）
        conn_index = (conn_index + 1) % connections.len();

        // 控制请求速率
        if let Some(interval) = interval {
            thread::sleep(interval);
        }
    }

    Ok(())
}
