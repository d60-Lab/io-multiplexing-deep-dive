use serde::{Deserialize, Serialize};
/// 性能指标收集模块
///
/// 用于统一收集和展示各种 IO 模型的性能数据：
/// - QPS (每秒请求数)
/// - 延迟分布 (P50, P90, P99)
/// - 连接数
/// - CPU 使用率
/// - 内存使用
use std::time::{Duration, Instant};

/// 性能指标
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Metrics {
    /// 服务器类型
    pub server_type: String,

    /// 测试时长
    pub duration: Duration,

    /// 总请求数
    pub total_requests: u64,

    /// 总连接数
    pub total_connections: u64,

    /// 并发连接数
    pub concurrent_connections: u64,

    /// QPS
    pub qps: f64,

    /// 延迟统计（毫秒）
    pub latency_p50: f64,
    pub latency_p90: f64,
    pub latency_p99: f64,
    pub latency_avg: f64,
    pub latency_max: f64,

    /// 失败请求数
    pub failed_requests: u64,
}

impl Metrics {
    pub fn new(server_type: &str) -> Self {
        Self {
            server_type: server_type.to_string(),
            duration: Duration::ZERO,
            total_requests: 0,
            total_connections: 0,
            concurrent_connections: 0,
            qps: 0.0,
            latency_p50: 0.0,
            latency_p90: 0.0,
            latency_p99: 0.0,
            latency_avg: 0.0,
            latency_max: 0.0,
            failed_requests: 0,
        }
    }

    /// 打印性能报告
    pub fn print_report(&self) {
        println!("\n{}", "=".repeat(60));
        println!("{:^60}", format!("性能测试报告: {}", self.server_type));
        println!("{}", "=".repeat(60));
        println!();
        println!("测试配置:");
        println!("  测试时长: {:.2}s", self.duration.as_secs_f64());
        println!("  并发连接数: {}", self.concurrent_connections);
        println!();
        println!("吞吐量:");
        println!("  总请求数: {}", self.total_requests);
        println!("  成功请求: {}", self.total_requests - self.failed_requests);
        println!("  失败请求: {}", self.failed_requests);
        println!("  QPS: {:.2} req/s", self.qps);
        println!();
        println!("延迟分布 (ms):");
        println!("  平均: {:.2}", self.latency_avg);
        println!("  P50:  {:.2}", self.latency_p50);
        println!("  P90:  {:.2}", self.latency_p90);
        println!("  P99:  {:.2}", self.latency_p99);
        println!("  最大: {:.2}", self.latency_max);
        println!();
        println!("{}", "=".repeat(60));
    }

    /// 保存为 JSON
    pub fn save_json(&self, path: &str) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }
}

/// 延迟统计收集器
pub struct LatencyCollector {
    latencies: Vec<Duration>,
}

impl LatencyCollector {
    pub fn new() -> Self {
        Self {
            latencies: Vec::new(),
        }
    }

    pub fn record(&mut self, latency: Duration) {
        self.latencies.push(latency);
    }

    pub fn calculate(&mut self) -> (f64, f64, f64, f64, f64) {
        if self.latencies.is_empty() {
            return (0.0, 0.0, 0.0, 0.0, 0.0);
        }

        self.latencies.sort();

        let len = self.latencies.len();
        let p50_idx = len / 2;
        let p90_idx = (len * 90) / 100;
        let p99_idx = (len * 99) / 100;

        let p50 = self.latencies[p50_idx].as_secs_f64() * 1000.0;
        let p90 = self.latencies[p90_idx].as_secs_f64() * 1000.0;
        let p99 = self.latencies[p99_idx].as_secs_f64() * 1000.0;

        let sum: Duration = self.latencies.iter().sum();
        let avg = (sum.as_secs_f64() / len as f64) * 1000.0;

        let max = self.latencies.last().unwrap().as_secs_f64() * 1000.0;

        (p50, p90, p99, avg, max)
    }
}

impl Default for LatencyCollector {
    fn default() -> Self {
        Self::new()
    }
}

/// 服务器统计信息
pub struct ServerStats {
    pub start_time: Instant,
    pub requests: u64,
    pub connections: u64,
}

impl ServerStats {
    pub fn new() -> Self {
        Self {
            start_time: Instant::now(),
            requests: 0,
            connections: 0,
        }
    }

    pub fn print_status(&self) {
        let elapsed = self.start_time.elapsed().as_secs();
        let qps = if elapsed > 0 {
            self.requests / elapsed
        } else {
            0
        };

        println!(
            "[运行时间: {}s] 连接数: {}, 总请求: {}, QPS: {}",
            elapsed, self.connections, self.requests, qps
        );
    }
}

impl Default for ServerStats {
    fn default() -> Self {
        Self::new()
    }
}
