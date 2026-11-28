// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Состояние ПК: процессор, память, видеокарта (nvidia-smi), диски, сеть, время работы.

use serde::Serialize;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use sysinfo::{CpuRefreshKind, Disks, MemoryRefreshKind, RefreshKind, System};

use crate::util;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gpu {
    pub name: String,
    pub load: u32,
    pub temp: u32,
    pub mem_used: u64,
    pub mem_total: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Disk {
    pub mount: String,
    pub total: u64,
    pub free: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub host: String,
    pub user: String,
    pub cpu: f32,
    pub cpu_name: String,
    pub cores: usize,
    pub ram_used: u64,
    pub ram_total: u64,
    pub gpu: Option<Gpu>,
    pub disks: Vec<Disk>,
    pub uptime: u64,
    pub ip: Option<String>,
}

struct Sampler {
    sys: System,
    cpu: f32,
    /// Предыдущий замер GetSystemTimes: (простой, ядро+пользователь).
    times: Option<(u64, u64)>,
    gpu: Option<(Instant, Option<Gpu>)>,
}

/// (простой, всего) в сотнях наносекунд с момента включения.
fn system_times() -> Option<(u64, u64)> {
    use windows_sys::Win32::Foundation::FILETIME;
    let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut idle, mut kernel, mut user) = (z, z, z);
    let ok = unsafe { windows_sys::Win32::System::Threading::GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    let v = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
    // Время ядра уже включает простой.
    (ok != 0).then(|| (v(idle), v(kernel) + v(user)))
}

impl Sampler {
    /// Загрузка процессора между двумя замерами — так же считает Диспетчер задач.
    /// (sysinfo на русской Windows отдаёт 0: счётчики PDH там локализованы.)
    fn sample_cpu(&mut self) {
        let Some(now) = system_times() else { return };
        if let Some(prev) = self.times {
            let (di, dt) = (now.0.saturating_sub(prev.0), now.1.saturating_sub(prev.1));
            if dt > 0 {
                self.cpu = ((1.0 - di as f64 / dt as f64) * 100.0).clamp(0.0, 100.0) as f32;
            }
        }
        self.times = Some(now);
    }
}

fn sampler() -> &'static Mutex<Sampler> {
    static S: OnceLock<Mutex<Sampler>> = OnceLock::new();
    S.get_or_init(|| {
        let sys = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing())
                .with_memory(MemoryRefreshKind::nothing().with_ram()),
        )
        .unwrap_or_else(|_| System::new().expect("sysinfo"));
        Mutex::new(Sampler { sys, cpu: 0.0, times: system_times(), gpu: None })
    })
}

/// Фоновый замер загрузки процессора (нужны два замера с интервалом).
pub fn start_sampler() {
    std::thread::spawn(|| loop {
        {
            sampler().lock().unwrap().sample_cpu();
        }
        std::thread::sleep(Duration::from_millis(1500));
    });
}

fn nvidia_smi() -> Option<Gpu> {
    let out = util::hidden("nvidia-smi")
        .args([
            "--query-gpu=name,utilization.gpu,temperature.gpu,memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let line = String::from_utf8_lossy(&out.stdout).lines().next()?.to_string();
    let f: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
    if f.len() < 5 {
        return None;
    }
    // Значения бывают дробными («50.02») или «[N/A]».
    let num = |s: &str| s.parse::<f64>().map(|v| v.round().max(0.0) as u64).unwrap_or(0);
    let mb = |s: &str| num(s) * 1024 * 1024;
    Some(Gpu {
        name: f[0].replace("NVIDIA GeForce ", "").replace("NVIDIA ", ""),
        load: num(f[1]) as u32,
        temp: num(f[2]) as u32,
        mem_used: mb(f[3]),
        mem_total: mb(f[4]),
    })
}

/// «12th Gen Intel(R) Core(TM) i5-12400F» → «Intel Core i5-12400F».
fn clean_cpu(name: &str) -> String {
    let mut n = name.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    if let Some(i) = n.find(" @ ") {
        n.truncate(i);
    }
    let words: Vec<&str> = n
        .split_whitespace()
        .filter(|w| !matches!(*w, "CPU" | "Processor" | "Gen") && !w.ends_with("th") && !w.ends_with("-Core"))
        .collect();
    words.join(" ")
}

/// Локальный IP: «подключаем» UDP-сокет (пакеты не отправляются) и смотрим свой адрес.
fn local_ip() -> Option<String> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("1.1.1.1:80").ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
}

/// Быстрая сводка для главного меню: (CPU %, RAM %).
pub fn quick() -> (f32, f32) {
    let mut s = sampler().lock().unwrap();
    s.sys.refresh_memory();
    let ram = s.sys.used_memory() as f32 / s.sys.total_memory().max(1) as f32 * 100.0;
    (s.cpu, ram)
}

pub fn snapshot() -> Snapshot {
    let (cpu, cpu_name, cores, ram_used, ram_total, gpu_cached) = {
        let mut s = sampler().lock().unwrap();
        s.sys.refresh_memory();
        let name = s.sys.cpus().first().map(|c| clean_cpu(c.brand())).unwrap_or_default();
        let cached = match &s.gpu {
            Some((t, g)) if t.elapsed() < Duration::from_secs(3) => Some(g.clone()),
            _ => None,
        };
        (s.cpu, name, s.sys.cpus().len(), s.sys.used_memory(), s.sys.total_memory(), cached)
    };
    let gpu = match gpu_cached {
        Some(g) => g,
        None => {
            let g = nvidia_smi();
            sampler().lock().unwrap().gpu = Some((Instant::now(), g.clone()));
            g
        }
    };
    let mut disks: Vec<Disk> = Disks::new_with_refreshed_list()
        .map(|d| {
            d.iter()
                .filter(|d| d.total_space() > 0)
                .map(|d| Disk {
                    mount: d.mount_point().to_string_lossy().trim_end_matches('\\').to_string(),
                    total: d.total_space(),
                    free: d.available_space(),
                })
                .collect()
        })
        .unwrap_or_default();
    disks.sort_by(|a, b| a.mount.cmp(&b.mount));
    disks.dedup_by(|a, b| a.mount == b.mount);
    Snapshot {
        host: util::computer_name(),
        user: util::user_name(),
        cpu,
        cpu_name,
        cores,
        ram_used,
        ram_total,
        gpu,
        disks,
        uptime: util::uptime_secs(),
        ip: local_ip(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cpu_names() {
        assert_eq!(super::clean_cpu("12th Gen Intel(R) Core(TM) i5-12400F"), "Intel Core i5-12400F");
        assert_eq!(super::clean_cpu("AMD Ryzen 5 5600X 6-Core Processor"), "AMD Ryzen 5 5600X");
        assert_eq!(super::clean_cpu("Intel(R) Core(TM) i7-8700 CPU @ 3.20GHz"), "Intel Core i7-8700");
    }
    #[test]
    fn cpu_and_gpu() {
        for _ in 0..3 {
            {
                super::sampler().lock().unwrap().sample_cpu();
            }
            std::thread::sleep(std::time::Duration::from_millis(700));
        }
        let snap = super::snapshot();
        println!("cpu={} gpu={:?}", snap.cpu, snap.gpu.as_ref().map(|g| (g.load, g.temp)));
        assert!(snap.cpu > 0.0, "загрузка CPU не может быть ровно 0 при работающих тестах");
        assert!(snap.ram_total > 0);
    }
}
