//! Compteurs de performance (PDH) : GPU par processus (comme le Gestionnaire des tâches),
//! débit disque et réseau totaux. Une seule requête PDH, collectée à chaque échantillon.
use crate::sys::wide;
use std::collections::HashMap;
use windows_sys::Win32::System::Performance::*;

pub struct Pdh {
    query: PDH_HQUERY,
    /// mémoire vidéo seule, dans sa propre requête : encore mesurée pendant un jeu en plein écran
    query_mem: PDH_HQUERY,
    gpu_engine: Option<PDH_HCOUNTER>,
    gpu_mem: Option<PDH_HCOUNTER>,
    gpu_adapter_mem: Option<PDH_HCOUNTER>,
    gpu_part: Option<PDH_HCOUNTER>,
    gpu_adapter_part: Option<PDH_HCOUNTER>,
    disk_read: Option<PDH_HCOUNTER>,
    disk_write: Option<PDH_HCOUNTER>,
    net_rx: Option<PDH_HCOUNTER>,
    net_tx: Option<PDH_HCOUNTER>,
    buf: Vec<u8>,
}

#[derive(Default, Clone)]
pub struct Sample {
    /// pid → % GPU (moteur le plus chargé, comme le Gestionnaire)
    pub gpu: HashMap<u32, f32>,
    /// pid → mémoire GPU dédiée
    pub gpu_mem: HashMap<u32, u64>,
    pub gpu_total: f32,
    /// mémoire dédiée réellement utilisée sur les adaptateurs
    pub gpu_mem_total: u64,
    /// pid → mémoire GPU partagée (prise dans la RAM)
    pub gpu_part: HashMap<u32, u64>,
    /// carte la plus utilisée : mémoire dédiée, mémoire partagée
    pub vram: u64,
    pub vram_part: u64,
    pub disk_read: f64,
    pub disk_write: f64,
    pub net_rx: f64,
    pub net_tx: f64,
}

unsafe impl Send for Pdh {}

const NOCAP: u32 = 0x8000;

impl Pdh {
    pub fn new(gpu: bool) -> Option<Pdh> {
        let mut q: PDH_HQUERY = std::ptr::null_mut();
        if unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut q) } != 0 {
            return None;
        }
        let mut qm: PDH_HQUERY = std::ptr::null_mut();
        if unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut qm) } != 0 {
            unsafe { PdhCloseQuery(q) };
            return None;
        }
        let ajouter = |q: PDH_HQUERY, path: &str| -> Option<PDH_HCOUNTER> {
            let mut c: PDH_HCOUNTER = std::ptr::null_mut();
            (unsafe { PdhAddEnglishCounterW(q, wide(path).as_ptr(), 0, &mut c) } == 0).then_some(c)
        };
        let add = |path: &str| ajouter(q, path);
        let mut p = Pdh {
            query: q,
            query_mem: qm,
            gpu_engine: None,
            gpu_mem: None,
            gpu_adapter_mem: None,
            gpu_part: None,
            gpu_adapter_part: None,
            disk_read: add(r"\PhysicalDisk(_Total)\Disk Read Bytes/sec"),
            disk_write: add(r"\PhysicalDisk(_Total)\Disk Write Bytes/sec"),
            net_rx: add(r"\Network Interface(*)\Bytes Received/sec"),
            net_tx: add(r"\Network Interface(*)\Bytes Sent/sec"),
            buf: Vec::new(),
        };
        if gpu {
            p.gpu_engine = add(r"\GPU Engine(*)\Utilization Percentage");
            p.gpu_mem = ajouter(qm, r"\GPU Process Memory(*)\Dedicated Usage");
            p.gpu_adapter_mem = ajouter(qm, r"\GPU Adapter Memory(*)\Dedicated Usage");
            p.gpu_part = ajouter(qm, r"\GPU Process Memory(*)\Shared Usage");
            p.gpu_adapter_part = ajouter(qm, r"\GPU Adapter Memory(*)\Shared Usage");
        }
        unsafe { PdhCollectQueryData(q) };
        Some(p)
    }

    fn array(&mut self, c: PDH_HCOUNTER, fmt: u32, mut f: impl FnMut(&str, f64)) {
        let mut size = 0u32;
        let mut count = 0u32;
        let r = unsafe { PdhGetFormattedCounterArrayW(c, fmt, &mut size, &mut count, std::ptr::null_mut()) };
        if r != PDH_MORE_DATA || size == 0 {
            return;
        }
        if self.buf.len() < size as usize {
            self.buf.resize(size as usize, 0);
        }
        let items = self.buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        let r = unsafe { PdhGetFormattedCounterArrayW(c, fmt, &mut size, &mut count, items) };
        if r != 0 {
            return;
        }
        for i in 0..count as usize {
            let it = unsafe { &*items.add(i) };
            if it.FmtValue.CStatus > 1 {
                continue;
            }
            let name = unsafe {
                let mut n = 0;
                while *it.szName.add(n) != 0 {
                    n += 1;
                }
                String::from_utf16_lossy(std::slice::from_raw_parts(it.szName, n))
            };
            let v = if fmt & PDH_FMT_LARGE != 0 { unsafe { it.FmtValue.Anonymous.largeValue as f64 } } else { unsafe { it.FmtValue.Anonymous.doubleValue } };
            f(&name, v);
        }
    }

    fn single(&self, c: Option<PDH_HCOUNTER>) -> f64 {
        let Some(c) = c else { return 0.0 };
        let mut v = PDH_FMT_COUNTERVALUE::default();
        if unsafe { PdhGetFormattedCounterValue(c, PDH_FMT_DOUBLE | NOCAP, std::ptr::null_mut(), &mut v) } != 0 || v.CStatus > 1 {
            return 0.0;
        }
        unsafe { v.Anonymous.doubleValue }
    }

    pub fn sample(&mut self) -> Sample {
        unsafe { PdhCollectQueryData(self.query) };
        let mut s = Sample { disk_read: self.single(self.disk_read), disk_write: self.single(self.disk_write), ..Default::default() };
        for (c, rx) in [(self.net_rx, true), (self.net_tx, false)] {
            let Some(c) = c else { continue };
            let mut sum = 0.0;
            self.array(c, PDH_FMT_DOUBLE | NOCAP, |name, v| {
                // interfaces virtuelles (filtres, isatap…) comptées en double : on les ignore
                let l = name.to_ascii_lowercase();
                if !(l.contains("isatap") || l.contains("loopback") || l.contains("teredo")) {
                    sum += v;
                }
            });
            if rx { s.net_rx = sum } else { s.net_tx = sum }
        }
        if let Some(c) = self.gpu_engine {
            // Instances : pid_1234_luid_0x..._phys_0_eng_3_engtype_3D
            let mut per_pid_type: HashMap<(u32, String), f64> = HashMap::new();
            let mut per_engine: HashMap<String, f64> = HashMap::new();
            self.array(c, PDH_FMT_DOUBLE | NOCAP, |name, v| {
                if v <= 0.0 {
                    return;
                }
                let Some(pid) = name.strip_prefix("pid_").and_then(|r| r.split('_').next()).and_then(|p| p.parse::<u32>().ok()) else { return };
                let engtype = name.rsplit("engtype_").next().unwrap_or("").to_string();
                let engine = name.split_once("_luid_").map(|(_, r)| r.to_string()).unwrap_or_default();
                *per_pid_type.entry((pid, engtype)).or_default() += v;
                *per_engine.entry(engine).or_default() += v;
            });
            for ((pid, _), v) in per_pid_type {
                let e = s.gpu.entry(pid).or_default();
                *e = e.max(v as f32);
            }
            s.gpu_total = per_engine.values().fold(0.0f64, |a, &b| a.max(b)).min(100.0) as f32;
        }
        self.memoire(&mut s);
        s
    }

    /// Mémoire vidéo seule (dédiée et partagée, par processus et par carte), le reste de `s` inchangé.
    pub fn memoire(&mut self, s: &mut Sample) {
        let (Some(carte), Some(carte_part)) = (self.gpu_adapter_mem, self.gpu_adapter_part) else { return };
        unsafe { PdhCollectQueryData(self.query_mem) };
        // une instance par carte (luid_0x…_phys_0) : la plus utilisée est celle qui affiche et qui joue
        let mut cartes: HashMap<String, (u64, u64)> = HashMap::new();
        self.array(carte, PDH_FMT_LARGE, |n, v| cartes.entry(n.to_string()).or_default().0 += v.max(0.0) as u64);
        self.array(carte_part, PDH_FMT_LARGE, |n, v| cartes.entry(n.to_string()).or_default().1 += v.max(0.0) as u64);
        s.gpu_mem_total = cartes.values().map(|c| c.0).sum();
        (s.vram, s.vram_part) = cartes.values().copied().max().unwrap_or_default();
        let part_totale: u64 = cartes.values().map(|c| c.1).sum();
        for (c, borne, map) in [(self.gpu_mem, s.gpu_mem_total, &mut s.gpu_mem), (self.gpu_part, part_totale, &mut s.gpu_part)] {
            map.clear();
            let Some(c) = c else { continue };
            self.array(c, PDH_FMT_LARGE, |name, v| {
                if let Some(pid) = name.strip_prefix("pid_").and_then(|r| r.split('_').next()).and_then(|p| p.parse::<u32>().ok()) {
                    *map.entry(pid).or_default() += v.max(0.0) as u64;
                }
            });
            // Windows renvoie parfois des valeurs absurdes (allocations partagées comptées en entier) :
            // un processus ne peut pas dépasser ce qu'utilise la carte.
            if borne > 0 {
                for v in map.values_mut() {
                    *v = (*v).min(borne);
                }
            }
        }
    }
}

impl Drop for Pdh {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
            PdhCloseQuery(self.query_mem);
        }
    }
}
