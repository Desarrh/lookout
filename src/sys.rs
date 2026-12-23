//! Accès bas niveau à Windows : liste des processus en un seul appel noyau,
//! chemins / lignes de commande, fenêtres, ports, actions (tuer, suspendre, priorité),
//! élévation, mémoire en veille, plan d'alimentation, remplacement du Gestionnaire des tâches.
#![allow(clippy::upper_case_acronyms, non_snake_case, non_camel_case_types)]

use socle::tr;
use std::collections::HashMap;
use std::ffi::c_void;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, LUID};
use windows_sys::Win32::System::Threading as th;
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(p: &[u16]) -> String {
    let n = p.iter().position(|&c| c == 0).unwrap_or(p.len());
    String::from_utf16_lossy(&p[..n])
}

// ---------- ntdll (API non documentées mais stables depuis Windows XP, utilisées par System Informer) ----------
#[repr(C)]
#[derive(Clone, Copy)]
struct UNICODE_STRING {
    Length: u16,
    MaximumLength: u16,
    Buffer: *const u16,
}

#[repr(C)]
struct SYSTEM_PROCESS_INFORMATION {
    NextEntryOffset: u32,
    NumberOfThreads: u32,
    WorkingSetPrivateSize: i64,
    HardFaultCount: u32,
    NumberOfThreadsHighWatermark: u32,
    CycleTime: u64,
    CreateTime: i64,
    UserTime: i64,
    KernelTime: i64,
    ImageName: UNICODE_STRING,
    BasePriority: i32,
    UniqueProcessId: usize,
    InheritedFromUniqueProcessId: usize,
    HandleCount: u32,
    SessionId: u32,
    UniqueProcessKey: usize,
    PeakVirtualSize: usize,
    VirtualSize: usize,
    PageFaultCount: u32,
    PeakWorkingSetSize: usize,
    WorkingSetSize: usize,
    QuotaPeakPagedPoolUsage: usize,
    QuotaPagedPoolUsage: usize,
    QuotaPeakNonPagedPoolUsage: usize,
    QuotaNonPagedPoolUsage: usize,
    PagefileUsage: usize,
    PeakPagefileUsage: usize,
    PrivatePageCount: usize,
    ReadOperationCount: i64,
    WriteOperationCount: i64,
    OtherOperationCount: i64,
    ReadTransferCount: i64,
    WriteTransferCount: i64,
    OtherTransferCount: i64,
}

#[repr(C)]
struct SYSTEM_THREAD_INFORMATION {
    KernelTime: i64,
    UserTime: i64,
    CreateTime: i64,
    WaitTime: u32,
    StartAddress: *const c_void,
    UniqueProcess: usize,
    UniqueThread: usize,
    Priority: i32,
    BasePriority: i32,
    ContextSwitches: u32,
    ThreadState: u32,
    WaitReason: u32,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
    fn NtSetSystemInformation(class: u32, buf: *const c_void, len: u32) -> i32;
    fn NtQueryInformationProcess(h: HANDLE, class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> i32;
    fn NtSuspendProcess(h: HANDLE) -> i32;
    fn NtResumeProcess(h: HANDLE) -> i32;
}

const SYSTEM_PROCESS_INFORMATION_CLASS: u32 = 5;
const SYSTEM_MEMORY_LIST_INFORMATION: u32 = 80;
const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;

/// Un processus tel que le noyau le décrit, à un instant donné.
#[derive(Clone)]
pub struct Raw {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub create_time: i64,
    /// temps CPU cumulé (unités de 100 ns)
    pub cpu_time: i64,
    /// « Mémoire » du Gestionnaire des tâches : plage de travail privée
    pub private_ws: u64,
    /// mémoire engagée (privée)
    pub commit: u64,
    /// pic de mémoire résidente (plage de travail) tenu par le noyau depuis le lancement
    pub peak_ws: u64,
    pub ws: u64,
    pub io_read: u64,
    pub io_write: u64,
    /// nombre d'opérations d'entrée-sortie (fichiers, tubes, réseau) depuis le lancement : une requête
    /// servie le fait bouger, même quand elle coûte trop peu de processeur pour être mesurée
    pub io_ops: u64,
    pub threads: u32,
    pub handles: u32,
    pub session: u32,
    pub base_prio: i32,
    pub suspended: bool,
}

/// Une seule lecture noyau pour tous les processus (comme System Informer), tampon réutilisé.
pub fn query_processes(buf: &mut Vec<u8>) -> Vec<Raw> {
    if buf.len() < 512 * 1024 {
        buf.resize(512 * 1024, 0);
    }
    loop {
        let mut ret = 0u32;
        let st = unsafe { NtQuerySystemInformation(SYSTEM_PROCESS_INFORMATION_CLASS, buf.as_mut_ptr().cast(), buf.len() as u32, &mut ret) };
        if st == STATUS_INFO_LENGTH_MISMATCH {
            let n = (ret as usize).max(buf.len()) + 128 * 1024;
            buf.resize(n, 0);
            continue;
        }
        if st < 0 {
            return Vec::new();
        }
        break;
    }
    let mut out = Vec::with_capacity(400);
    let mut off = 0usize;
    loop {
        // SAFETY : le noyau a rempli le tampon avec une liste chaînée d'entrées alignées.
        let p = unsafe { &*(buf.as_ptr().add(off) as *const SYSTEM_PROCESS_INFORMATION) };
        let name = if p.ImageName.Buffer.is_null() {
            if p.UniqueProcessId == 0 { tr!("Processus inactif du système").to_string() } else { "System".to_string() }
        } else {
            let s = unsafe { std::slice::from_raw_parts(p.ImageName.Buffer, p.ImageName.Length as usize / 2) };
            String::from_utf16_lossy(s)
        };
        // Suspendu = tous les threads en attente pour la raison « Suspended » (5)
        let nt = p.NumberOfThreads as usize;
        let threads_ptr = unsafe { (p as *const SYSTEM_PROCESS_INFORMATION).add(1) as *const SYSTEM_THREAD_INFORMATION };
        let mut suspended = nt > 0 && p.UniqueProcessId != 0;
        for i in 0..nt {
            let t = unsafe { &*threads_ptr.add(i) };
            if !(t.ThreadState == 5 && t.WaitReason == 5) {
                suspended = false;
                break;
            }
        }
        out.push(Raw {
            pid: p.UniqueProcessId as u32,
            ppid: p.InheritedFromUniqueProcessId as u32,
            name,
            create_time: p.CreateTime,
            cpu_time: p.UserTime + p.KernelTime,
            private_ws: p.WorkingSetPrivateSize.max(0) as u64,
            commit: p.PrivatePageCount as u64,
            peak_ws: p.PeakWorkingSetSize as u64,
            ws: p.WorkingSetSize as u64,
            io_read: p.ReadTransferCount.max(0) as u64,
            io_write: p.WriteTransferCount.max(0) as u64,
            io_ops: p.ReadOperationCount.wrapping_add(p.WriteOperationCount).wrapping_add(p.OtherOperationCount).max(0) as u64,
            threads: p.NumberOfThreads,
            handles: p.HandleCount,
            session: p.SessionId,
            base_prio: p.BasePriority,
            suspended,
        });
        if p.NextEntryOffset == 0 {
            break;
        }
        off += p.NextEntryOffset as usize;
        if off >= buf.len() {
            break;
        }
    }
    out
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn open(pid: u32, access: u32) -> Option<Handle> {
    let h = unsafe { th::OpenProcess(access, 0, pid) };
    if h.is_null() { None } else { Some(Handle(h)) }
}

/// Date de création (100 ns, comme `CreateTime` du noyau) d'un processus ouvert.
fn creation_time(h: &Handle) -> Option<i64> {
    let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    (unsafe { th::GetProcessTimes(h.0, &mut c, &mut e, &mut k, &mut u) } != 0).then(|| ft(c) as i64)
}

/// Ouvre le processus `pid` **seulement s'il s'agit toujours du même** (même date de création que
/// `ctime`) : un PID libéré peut être réutilisé par un autre processus entre la mesure et l'action.
fn open_checked(pid: u32, ctime: i64, access: u32, what: &str) -> Result<Handle, String> {
    let h = open(pid, access | th::PROCESS_QUERY_LIMITED_INFORMATION).ok_or_else(|| access_err(what))?;
    match creation_time(&h) {
        Some(t) if t == ctime => Ok(h),
        Some(_) => Err(tr!("ce processus s’est terminé (son PID a été réutilisé)").into()),
        None => Err(last_err()),
    }
}

/// Chemin complet de l'exe (accès « limité » : marche sans admin pour les processus de l'utilisateur).
pub fn process_path(pid: u32) -> Option<String> {
    let h = open(pid, th::PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    let ok = unsafe { th::QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &mut n) };
    (ok != 0).then(|| String::from_utf16_lossy(&buf[..n as usize]))
}

/// Ligne de commande (Windows 8.1+, accès limité suffisant).
pub fn process_cmdline(pid: u32) -> Option<String> {
    let h = open(pid, th::PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut buf: Vec<u8> = vec![0; 4096];
    loop {
        let mut ret = 0u32;
        let st = unsafe { NtQueryInformationProcess(h.0, PROCESS_COMMAND_LINE_INFORMATION, buf.as_mut_ptr().cast(), buf.len() as u32, &mut ret) };
        if st == STATUS_INFO_LENGTH_MISMATCH || st == 0x8000_0005u32 as i32 || st == 0xC000_0023u32 as i32 {
            if ret as usize <= buf.len() || ret > 1 << 20 {
                return None;
            }
            buf.resize(ret as usize, 0);
            continue;
        }
        if st < 0 {
            return None;
        }
        break;
    }
    let us = unsafe { &*(buf.as_ptr() as *const UNICODE_STRING) };
    if us.Buffer.is_null() || us.Length == 0 {
        return None;
    }
    let s = unsafe { std::slice::from_raw_parts(us.Buffer, us.Length as usize / 2) };
    Some(String::from_utf16_lossy(s))
}

/// Dossier de travail d'un processus, lu dans ses paramètres (PEB, 64 bits). `None` si Windows refuse.
pub fn process_cwd(pid: u32) -> Option<String> {
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    let h = open(pid, th::PROCESS_QUERY_LIMITED_INFORMATION | th::PROCESS_VM_READ)?;
    let lire = |adr: usize, buf: &mut [u8]| adr != 0 && unsafe { ReadProcessMemory(h.0, adr as *const c_void, buf.as_mut_ptr().cast(), buf.len(), std::ptr::null_mut()) } != 0;
    let mot = |adr: usize| {
        let mut b = [0u8; 8];
        lire(adr, &mut b).then(|| usize::from_le_bytes(b))
    };
    // PROCESS_BASIC_INFORMATION : le 2e mot est l'adresse du PEB
    let mut pbi = [0usize; 6];
    if unsafe { NtQueryInformationProcess(h.0, 0, pbi.as_mut_ptr().cast(), std::mem::size_of_val(&pbi) as u32, std::ptr::null_mut()) } < 0 {
        return None;
    }
    // PEB + 0x20 : ProcessParameters ; + 0x38 : CurrentDirectory.DosPath (UNICODE_STRING)
    let params = mot(pbi[1].checked_add(0x20)?)?;
    let octets = (mot(params.checked_add(0x38)?)? & 0xFFFF) & !1;
    let mut b = vec![0u8; octets];
    if octets == 0 || !lire(mot(params.checked_add(0x40)?)?, &mut b) {
        return None;
    }
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(String::from_utf16_lossy(&w))
}

/// Secondes écoulées depuis une date de création du noyau.
pub fn age_secs(create_time: i64) -> u64 {
    let mut f = FILETIME::default();
    unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime(&mut f) };
    ((ft(f) as i64 - create_time).max(0) / 10_000_000) as u64
}

/// PID → services Windows qu'il héberge (lecture seule, sans admin).
pub fn services() -> HashMap<u32, Vec<String>> {
    use windows_sys::Win32::System::Services::*;
    let mut out: HashMap<u32, Vec<String>> = HashMap::new();
    let scm = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_ENUMERATE_SERVICE) };
    if scm.is_null() {
        return out;
    }
    // u64 : tampon aligné pour les structures ; 256 Ko = le maximum accepté par l'API
    let mut buf = vec![0u64; 32 * 1024];
    let mut reprise = 0u32;
    loop {
        let (mut manque, mut n) = (0u32, 0u32);
        let ok = unsafe { EnumServicesStatusExW(scm, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_ACTIVE, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut manque, &mut n, &mut reprise, std::ptr::null()) };
        for i in 0..n as usize {
            // SAFETY : Windows a écrit `n` structures au début du tampon, les noms à la suite
            let e = unsafe { &*buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>().add(i) };
            let mut l = 0;
            while unsafe { *e.lpServiceName.add(l) } != 0 {
                l += 1;
            }
            let nom = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(e.lpServiceName, l) });
            out.entry(e.ServiceStatusProcess.dwProcessId).or_default().push(nom);
        }
        if ok != 0 || n == 0 || reprise == 0 {
            break;
        }
    }
    unsafe { CloseServiceHandle(scm) };
    out.remove(&0);
    out
}

/// Processus qui tiennent ces fichiers ouverts : (PID, date de création). Restart Manager, sans admin ;
/// on ne fait que lire la liste, rien n'est fermé ni redémarré.
pub fn utilisateurs_de(fichiers: &[std::path::PathBuf]) -> Result<Vec<(u32, i64)>, u32> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::RestartManager::*;
    let (mut session, mut cle) = (0u32, [0u16; CCH_RM_SESSION_KEY as usize + 1]);
    let r = unsafe { RmStartSession(&mut session, 0, cle.as_mut_ptr()) };
    if r != 0 {
        return Err(r);
    }
    let noms: Vec<Vec<u16>> = fichiers.iter().map(|f| f.as_os_str().encode_wide().chain([0]).collect()).collect();
    let ptrs: Vec<*const u16> = noms.iter().map(|n| n.as_ptr()).collect();
    let mut r = unsafe { RmRegisterResources(session, ptrs.len() as u32, ptrs.as_ptr(), 0, std::ptr::null(), 0, std::ptr::null()) };
    let mut infos: Vec<RM_PROCESS_INFO> = Vec::new();
    // la liste peut grandir entre deux appels : quelques essais, puis l'erreur 234 (« more data »)
    for _ in 0..5 {
        if r != 0 && r != 234 {
            break;
        }
        let (mut besoin, mut n, mut raison) = (0u32, infos.len() as u32, 0u32);
        r = unsafe { RmGetList(session, &mut besoin, &mut n, infos.as_mut_ptr(), &mut raison) };
        if r != 234 {
            infos.truncate(n as usize);
            break;
        }
        infos = vec![unsafe { std::mem::zeroed() }; besoin as usize + 4];
    }
    unsafe { RmEndSession(session) };
    if r != 0 { Err(r) } else { Ok(infos.iter().map(|i| (i.Process.dwProcessId, ft(i.Process.ProcessStartTime) as i64)).collect()) }
}

// ---------- Fenêtres ----------
/// Une fenêtre sans titre, ou rattachée à une autre, compte si on peut vraiment s'en servir : ni bulle,
/// ni calque, ni outil flottant, et assez grande.
fn vraie_fenetre(style_ex: u32, largeur: i32, hauteur: i32) -> bool {
    style_ex & (wm::WS_EX_TOOLWINDOW | wm::WS_EX_NOACTIVATE | wm::WS_EX_TRANSPARENT) == 0 && largeur >= 120 && hauteur >= 60
}

/// pid → titre de sa première fenêtre visible (non masquée par DWM) ; vide si aucune n'a de titre. Vrai si
/// l'une d'elles ne répond plus.
pub fn windows() -> HashMap<u32, (String, bool)> {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> windows_sys::core::BOOL {
        let map = unsafe { &mut *(lp as *mut HashMap<u32, (String, bool)>) };
        unsafe {
            if wm::IsWindowVisible(h) == 0 {
                return 1;
            }
            let mut pid = 0u32;
            wm::GetWindowThreadProcessId(h, &mut pid);
            // la nôtre : lire son titre attendrait que le fil de la fenêtre soit libre
            if pid == std::process::id() {
                map.insert(pid, ("Lookout".into(), false));
                return 1;
            }
            let fige = wm::IsHungAppWindow(h) != 0;
            // déjà un titre pour ce processus : rien de plus à apprendre
            if let Some(w) = map.get_mut(&pid).filter(|w| !w.0.is_empty()) {
                w.1 |= fige;
                return 1;
            }
            let mut cloaked = 0u32;
            windows_sys::Win32::Graphics::Dwm::DwmGetWindowAttribute(h, 14 /* DWMWA_CLOAKED */, (&mut cloaked as *mut u32).cast(), 4);
            // DWM_CLOAKED_SHELL (2) = sur un autre bureau virtuel : c'est une vraie fenêtre.
            // Seules les fenêtres masquées par l'app elle-même ou héritées (1, 4) sont ignorées.
            if cloaked & !2 != 0 {
                return 1;
            }
            let len = wm::GetWindowTextLengthW(h);
            if len == 0 || !wm::GetWindow(h, wm::GW_OWNER).is_null() {
                let mut r = windows_sys::Win32::Foundation::RECT::default();
                wm::GetWindowRect(h, &mut r);
                if !vraie_fenetre(wm::GetWindowLongW(h, wm::GWL_EXSTYLE) as u32, r.right - r.left, r.bottom - r.top) {
                    return 1;
                }
            }
            let mut buf = vec![0u16; len as usize + 1];
            let n = wm::GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
            let fige = fige || map.get(&pid).is_some_and(|w| w.1);
            map.insert(pid, (String::from_utf16_lossy(&buf[..n.max(0) as usize]), fige));
        }
        1
    }
    let mut map: HashMap<u32, (String, bool)> = HashMap::new();
    unsafe { wm::EnumWindows(Some(cb), &mut map as *mut _ as LPARAM) };
    map
}

/// Le bureau et la barre des tâches : leur demander de se fermer ouvre « Arrêter Windows ».
const CLASSES_BUREAU: &[&str] = &["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

/// Fenêtres visibles de premier niveau d'un processus, sans le bureau ni la barre des tâches.
fn top_windows_of(pid: u32) -> Vec<HWND> {
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> windows_sys::core::BOOL {
        let (pid, v) = unsafe { &mut *(lp as *mut (u32, Vec<HWND>)) };
        let mut p = 0u32;
        unsafe { wm::GetWindowThreadProcessId(h, &mut p) };
        if p == *pid && unsafe { wm::IsWindowVisible(h) != 0 && wm::GetWindow(h, wm::GW_OWNER).is_null() } {
            let mut classe = [0u16; 64];
            let n = unsafe { wm::GetClassNameW(h, classe.as_mut_ptr(), classe.len() as i32) }.max(0) as usize;
            if !CLASSES_BUREAU.contains(&String::from_utf16_lossy(&classe[..n]).as_str()) {
                v.push(h);
            }
        }
        1
    }
    let mut st: (u32, Vec<HWND>) = (pid, Vec::new());
    unsafe { wm::EnumWindows(Some(cb), &mut st as *mut _ as LPARAM) };
    st.1
}

pub fn focus_window_of(pid: u32) -> bool {
    let ws = top_windows_of(pid);
    let Some(&h) = ws.first() else { return false };
    unsafe {
        if wm::IsIconic(h) != 0 {
            wm::ShowWindow(h, wm::SW_RESTORE);
        }
        wm::SetForegroundWindow(h) != 0
    }
}

// ---------- Ports ----------
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub tcp: bool,
    pub port: u16,
    /// écoute seulement sur la boucle locale (127.0.0.1 / ::1)
    pub local_only: bool,
    /// écoute sur toutes les interfaces (0.0.0.0 / ::) : joignable depuis le réseau
    pub toutes: bool,
}

/// Ports TCP en écoute et UDP ouverts, par processus.
pub fn ports() -> HashMap<u32, Vec<Port>> {
    reseau(true).0
}

/// Ports ouverts par processus (UDP seulement si demandé), et processus dont un port en écoute a un
/// client connecté en ce moment (un onglet ouvert sur un serveur de dev, par exemple).
pub fn reseau(avec_udp: bool) -> (HashMap<u32, Vec<Port>>, std::collections::HashSet<u32>) {
    use windows_sys::Win32::NetworkManagement::IpHelper as ip;
    // états TCP de Windows (MIB_TCP_STATE)
    const ECOUTE: u32 = 2;
    const ETABLIE: u32 = 5;
    let mut map: HashMap<u32, Vec<Port>> = HashMap::new();
    let mut etablies: Vec<(u32, u16)> = Vec::new();
    let fetch = |udp: bool, af: u32| -> Vec<u8> {
        let mut size = 0u32;
        let mut buf: Vec<u8> = Vec::new();
        for _ in 0..4 {
            let r = unsafe {
                if udp {
                    ip::GetExtendedUdpTable(buf.as_mut_ptr().cast(), &mut size, 0, af, ip::UDP_TABLE_OWNER_PID, 0)
                } else {
                    ip::GetExtendedTcpTable(buf.as_mut_ptr().cast(), &mut size, 0, af, ip::TCP_TABLE_OWNER_PID_ALL, 0)
                }
            };
            if r == 0 {
                return buf;
            }
            if r != 122 {
                return Vec::new();
            }
            buf.resize(size as usize + 1024, 0);
            size = buf.len() as u32;
        }
        Vec::new()
    };
    fn rows(buf: &[u8], row: usize) -> Vec<&[u8]> {
        if buf.len() < 4 {
            return Vec::new();
        }
        let n = u32::from_ne_bytes(buf[0..4].try_into().unwrap()) as usize;
        (0..n).filter_map(|i| buf.get(4 + i * row..4 + (i + 1) * row)).collect()
    }
    let u = |b: &[u8], o: usize| u32::from_ne_bytes(b[o..o + 4].try_into().unwrap());
    let port = |v: u32| u16::from_be((v & 0xFFFF) as u16);
    let mut add = |pid: u32, p: Port| {
        let v = map.entry(pid).or_default();
        match v.iter_mut().find(|x| x.tcp == p.tcp && x.port == p.port) {
            // même port en IPv4 et IPv6 : « local » seulement si les deux le sont
            Some(x) => {
                x.local_only &= p.local_only;
                x.toutes |= p.toutes;
            }
            None => v.push(p),
        }
    };
    // TCP v4 : state, local, lport, remote, rport, pid
    for r in rows(&fetch(false, 2), 24) {
        match u(r, 0) {
            ECOUTE => add(u(r, 20), Port { tcp: true, port: port(u(r, 8)), local_only: r[4] == 127, toutes: u(r, 4) == 0 }),
            ETABLIE => etablies.push((u(r, 20), port(u(r, 8)))),
            _ => {}
        }
    }
    // TCP v6 : addr[16], scope, lport, raddr[16], rscope, rport, state, pid
    for r in rows(&fetch(false, 23), 56) {
        let lo = r[..15].iter().all(|&b| b == 0) && r[15] == 1;
        match u(r, 48) {
            ECOUTE => add(u(r, 52), Port { tcp: true, port: port(u(r, 20)), local_only: lo, toutes: r[..16] == [0; 16] }),
            ETABLIE => etablies.push((u(r, 52), port(u(r, 20)))),
            _ => {}
        }
    }
    if avec_udp {
        for r in rows(&fetch(true, 2), 12) {
            add(u(r, 8), Port { tcp: false, port: port(u(r, 4)), local_only: r[0] == 127, toutes: u(r, 0) == 0 });
        }
        for r in rows(&fetch(true, 23), 28) {
            let lo = r[..15].iter().all(|&b| b == 0) && r[15] == 1;
            add(u(r, 24), Port { tcp: false, port: port(u(r, 20)), local_only: lo, toutes: r[..16] == [0; 16] });
        }
    }
    for v in map.values_mut() {
        v.sort_by_key(|p| (!p.tcp, p.port));
    }
    // un client : une connexion établie dont le port local est l'un de ceux que le processus écoute
    let clients = etablies.into_iter().filter(|(pid, p)| map.get(pid).is_some_and(|v| v.iter().any(|x| x.tcp && x.port == *p))).map(|(pid, _)| pid).collect();
    (map, clients)
}

// ---------- Totaux système ----------
fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

/// (inactif, noyau+utilisateur) cumulés, en 100 ns.
pub fn system_times() -> (u64, u64) {
    let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { th::GetSystemTimes(&mut i, &mut k, &mut u) };
    (ft(i), ft(k) + ft(u))
}

pub struct Mem {
    pub total: u64,
    pub avail: u64,
    pub commit_total: u64,
    pub commit_limit: u64,
}

pub fn memory() -> Mem {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut m) };
    Mem {
        total: m.ullTotalPhys,
        avail: m.ullAvailPhys,
        commit_total: m.ullTotalPageFile - m.ullAvailPageFile,
        commit_limit: m.ullTotalPageFile,
    }
}

pub fn cpu_count() -> u32 {
    unsafe { th::GetActiveProcessorCount(0xFFFF) }.max(1)
}

/// Mémoire en veille (cache) en octets — lisible seulement en admin.
pub fn standby_bytes() -> Option<u64> {
    #[repr(C)]
    struct MemList {
        zero: usize,
        free: usize,
        modified: usize,
        modified_no_write: usize,
        bad: usize,
        standby: [usize; 8],
        repurposed: [usize; 8],
        modified_pagefile: usize,
    }
    let mut m: MemList = unsafe { std::mem::zeroed() };
    let st = unsafe {
        NtQuerySystemInformation(SYSTEM_MEMORY_LIST_INFORMATION, (&mut m as *mut MemList).cast(), std::mem::size_of::<MemList>() as u32, std::ptr::null_mut())
    };
    (st >= 0).then(|| m.standby.iter().sum::<usize>() as u64 * 4096)
}

// ---------- Actions ----------
/// Windows s'arrête (écran bleu) si ce processus meurt : c'est lui qui le dit, sans liste à tenir.
fn est_critique(h: &Handle) -> bool {
    let mut c = 0;
    (unsafe { th::IsProcessCritical(h.0, &mut c) }) != 0 && c != 0
}

pub fn kill(pid: u32, ctime: i64) -> Result<(), String> {
    let h = open_checked(pid, ctime, th::PROCESS_TERMINATE, "tuer")?;
    if est_critique(&h) {
        return Err(tr!("vital pour Windows").into());
    }
    if unsafe { th::TerminateProcess(h.0, 1) } == 0 {
        return Err(last_err());
    }
    Ok(())
}

pub fn suspend(pid: u32, ctime: i64, on: bool) -> Result<(), String> {
    let h = open_checked(pid, ctime, 0x0800 /* PROCESS_SUSPEND_RESUME */, "suspendre")?;
    let st = unsafe { if on { NtSuspendProcess(h.0) } else { NtResumeProcess(h.0) } };
    if st < 0 { Err(tr!("échec ({c})", c = format!("0x{st:08X}"))) } else { Ok(()) }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Prio {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
    Realtime,
}

impl Prio {
    pub const ALL: [Prio; 6] = [Prio::Realtime, Prio::High, Prio::AboveNormal, Prio::Normal, Prio::BelowNormal, Prio::Idle];
    pub fn label(self) -> &'static str {
        match self {
            Prio::Idle => tr!("Faible"),
            Prio::BelowNormal => tr!("Inférieure à la normale"),
            Prio::Normal => tr!("Normale"),
            Prio::AboveNormal => tr!("Supérieure à la normale"),
            Prio::High => tr!("Haute"),
            Prio::Realtime => tr!("Temps réel"),
        }
    }
    pub fn short(self) -> &'static str {
        match self {
            Prio::Idle => tr!("prio. faible"),
            Prio::BelowNormal => tr!("prio. basse"),
            Prio::Normal => "",
            Prio::AboveNormal => tr!("prio. +"),
            Prio::High => tr!("prio. haute"),
            Prio::Realtime => tr!("temps réel"),
        }
    }
    /// Classe déduite de la priorité de base renvoyée par le noyau.
    pub fn from_base(b: i32) -> Prio {
        match b {
            ..=4 => Prio::Idle,
            5..=7 => Prio::BelowNormal,
            8..=9 => Prio::Normal,
            10..=12 => Prio::AboveNormal,
            13..=23 => Prio::High,
            _ => Prio::Realtime,
        }
    }
    fn class(self) -> u32 {
        match self {
            Prio::Idle => th::IDLE_PRIORITY_CLASS,
            Prio::BelowNormal => th::BELOW_NORMAL_PRIORITY_CLASS,
            Prio::Normal => th::NORMAL_PRIORITY_CLASS,
            Prio::AboveNormal => th::ABOVE_NORMAL_PRIORITY_CLASS,
            Prio::High => th::HIGH_PRIORITY_CLASS,
            Prio::Realtime => th::REALTIME_PRIORITY_CLASS,
        }
    }
}

pub fn set_priority(pid: u32, ctime: i64, p: Prio) -> Result<(), String> {
    let h = open_checked(pid, ctime, th::PROCESS_SET_INFORMATION, "modifier")?;
    if unsafe { th::SetPriorityClass(h.0, p.class()) } == 0 {
        return Err(last_err());
    }
    Ok(())
}

/// Mode efficacité de Windows 11 (EcoQoS) : fréquence basse et cœurs économes. Comme le Gestionnaire
/// des tâches, la priorité « normale » passe aussi à « faible » ; la couper rend l'inverse.
pub fn set_eco(pid: u32, ctime: i64, on: bool) -> Result<(), String> {
    let h = open_checked(pid, ctime, th::PROCESS_SET_INFORMATION, "modifier")?;
    let s = th::PROCESS_POWER_THROTTLING_STATE {
        Version: th::PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        // 0 : Windows décide de nouveau tout seul
        ControlMask: if on { th::PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
        StateMask: if on { th::PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
    };
    if unsafe { th::SetProcessInformation(h.0, th::ProcessPowerThrottling, (&s as *const th::PROCESS_POWER_THROTTLING_STATE).cast(), std::mem::size_of_val(&s) as u32) } == 0 {
        return Err(last_err());
    }
    let (de, a) = if on { (th::NORMAL_PRIORITY_CLASS, th::IDLE_PRIORITY_CLASS) } else { (th::IDLE_PRIORITY_CLASS, th::NORMAL_PRIORITY_CLASS) };
    if unsafe { th::GetPriorityClass(h.0) } == de {
        unsafe { th::SetPriorityClass(h.0, a) };
    }
    Ok(())
}

/// Le processus est-il en mode efficacité (demandé par lui-même, par Windows ou par nous) ?
pub fn eco_actif(pid: u32) -> bool {
    let Some(h) = open(pid, th::PROCESS_QUERY_LIMITED_INFORMATION) else { return false };
    let mut s = th::PROCESS_POWER_THROTTLING_STATE { Version: th::PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: 0, StateMask: 0 };
    let ok = unsafe { th::GetProcessInformation(h.0, th::ProcessPowerThrottling, (&mut s as *mut th::PROCESS_POWER_THROTTLING_STATE).cast(), std::mem::size_of_val(&s) as u32) };
    ok != 0 && s.StateMask & s.ControlMask & th::PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0
}

/// Mémoire dédiée de la carte graphique principale, lue une fois dans le registre (la carte n'est pas
/// réveillée). 0 si inconnue.
pub fn vram_totale() -> u64 {
    use windows_sys::Win32::System::Registry::*;
    static V: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        (0..16)
            .filter_map(|i| {
                let cle = format!(r"SYSTEM\CurrentControlSet\Control\Class\{{4d36e968-e325-11ce-bfc1-08002be10318}}\{i:04}");
                let (mut v, mut n) = (0u64, 8u32);
                let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, wide(&cle).as_ptr(), wide("HardwareInformation.qwMemorySize").as_ptr(), RRF_RT_ANY, std::ptr::null_mut(), (&mut v as *mut u64).cast(), &mut n) };
                (r == 0).then_some(v)
            })
            .max()
            .unwrap_or(0)
    })
}

/// Demande poliment aux fenêtres visibles de se fermer (comme cliquer sur ×). `Ok(false)` : il n'y en a
/// aucune ; `Err` : le processus a changé entre-temps (PID réutilisé).
pub fn close_gracefully(pid: u32, ctime: i64) -> Result<bool, String> {
    let _h = open_checked(pid, ctime, 0, "fermer")?;
    let ws = top_windows_of(pid);
    for &h in &ws {
        unsafe { wm::PostMessageW(h, wm::WM_CLOSE, 0, 0) };
    }
    Ok(!ws.is_empty())
}

fn last_err() -> String {
    std::io::Error::last_os_error().to_string()
}

fn access_err(what: &str) -> String {
    if is_elevated() {
        tr!("accès refusé (impossible de {what} ce processus protégé)", what = tr!(what))
    } else {
        tr!("accès refusé — relance Lookout en admin pour {what} ce processus", what = tr!(what))
    }
}

/// Vide la plage de travail d'un processus sans le fermer : ses pages partent en mémoire « modifiée / en veille »
/// et la RAM redevient disponible ; il les relira (un peu plus lentement) quand il en aura besoin.
/// Renvoie les octets libérés (plage de travail avant − après).
pub fn trim(pid: u32, ctime: i64) -> Result<u64, String> {
    use windows_sys::Win32::System::ProcessStatus::{K32EmptyWorkingSet, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    let h = open_checked(pid, ctime, 0x0100 /* PROCESS_SET_QUOTA */, "mettre en veille")?;
    let ws = || {
        let mut c: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if unsafe { K32GetProcessMemoryInfo(h.0, &mut c, c.cb) } != 0 { c.WorkingSetSize as u64 } else { 0 }
    };
    let before = ws();
    if unsafe { K32EmptyWorkingSet(h.0) } == 0 {
        return Err(last_err());
    }
    Ok(before.saturating_sub(ws()))
}

/// Précharge la mémoire privée d'un processus (pages renvoyées au fichier d'échange) : Windows relit
/// en arrière-plan, en grosses lectures, au lieu de défauts de page un par un au premier clic.
/// Les pages reviennent en cache « en veille » et sont remappées sans disque quand l'app y touche.
/// Renvoie les octets demandés.
pub fn prefetch(pid: u32, ctime: i64) -> Result<u64, String> {
    use windows_sys::Win32::System::Memory::*;
    let h = open_checked(pid, ctime, th::PROCESS_QUERY_INFORMATION | 0x0008 /* PROCESS_VM_OPERATION */ | 0x0010 /* PROCESS_VM_READ */, "réveiller")?;
    let mut ranges: Vec<WIN32_MEMORY_RANGE_ENTRY> = Vec::new();
    let mut addr: usize = 0;
    let mut total: u64 = 0;
    loop {
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        let n = unsafe { VirtualQueryEx(h.0, addr as *const _, &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
        if n == 0 {
            break;
        }
        let usable = mbi.State == MEM_COMMIT && mbi.Type == MEM_PRIVATE && mbi.Protect & (PAGE_GUARD | PAGE_NOACCESS) == 0 && mbi.Protect != 0;
        if usable {
            ranges.push(WIN32_MEMORY_RANGE_ENTRY { VirtualAddress: mbi.BaseAddress, NumberOfBytes: mbi.RegionSize });
            total += mbi.RegionSize as u64;
        }
        let next = (mbi.BaseAddress as usize).saturating_add(mbi.RegionSize);
        if next <= addr || total > 8 << 30 {
            break;
        }
        addr = next;
    }
    if ranges.is_empty() {
        return Ok(0);
    }
    if unsafe { PrefetchVirtualMemory(h.0, ranges.len(), ranges.as_ptr(), 0) } == 0 {
        return Err(last_err());
    }
    Ok(total)
}

/// Processus suspendus **maintenant** (lecture noyau fraîche, ~3 ms) : la dernière mesure peut
/// dater d'une seconde, et suspendre deux fois empile les suspensions.
pub fn suspended_now() -> std::collections::HashSet<(u32, i64)> {
    query_processes(&mut Vec::new()).into_iter().filter(|r| r.suspended).map(|r| (r.pid, r.create_time)).collect()
}

/// Ouvre un programme, un dossier, un fichier ou une adresse, comme la fenêtre « Exécuter » de Windows.
pub fn executer(ligne: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let ligne = crate::startup::expand(ligne.trim());
    // un chemin avec des espaces, tapé sans guillemets, ou un programme et ses arguments
    let (quoi, args) = if std::path::Path::new(&ligne).exists() {
        (ligne.as_str(), "")
    } else {
        let n = crate::hunter::split_args(&ligne).first().map_or(0, |a| a.len());
        (ligne[..n].trim_matches('"'), ligne[n..].trim())
    };
    if quoi.is_empty() {
        return Err(tr!("rien à exécuter").into());
    }
    if cfg!(test) {
        return Err(format!("{quoi}|{args}"));
    }
    unsafe { windows_sys::Win32::System::Com::CoInitializeEx(std::ptr::null(), windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32) };
    let dossier = std::env::var("USERPROFILE").unwrap_or_default();
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), std::ptr::null(), wide(quoi).as_ptr(), wide(args).as_ptr(), wide(&dossier).as_ptr(), wm::SW_SHOWNORMAL) } as isize;
    match r {
        33.. => Ok(()),
        2 | 3 => Err(tr!("« {x} » introuvable", x = quoi)),
        _ => Err(tr!("« {x} » n’a pas pu s’ouvrir", x = quoi)),
    }
}

/// L'Explorateur tient-il le bureau et la barre des tâches ?
pub fn bureau_present() -> bool {
    !unsafe { wm::GetShellWindow() }.is_null()
}

/// Redémarre l'Explorateur (bureau, barre des tâches), ou le rouvre s'il a disparu. Jamais dans un test.
pub fn relancer_explorateur() -> Result<(), String> {
    if cfg!(test) || socle::testmode::enabled() {
        return Err("test".into());
    }
    let pid_bureau = || {
        let mut pid = 0u32;
        unsafe { wm::GetWindowThreadProcessId(wm::GetShellWindow(), &mut pid) };
        pid
    };
    let avant = pid_bureau();
    if avant != 0 {
        if process_path(avant).map(|p| crate::qol::game_key(&p)).as_deref() != Some("explorer.exe") {
            return Err(tr!("le bureau n’est pas celui de Windows").into());
        }
        let h = open(avant, th::PROCESS_TERMINATE | 0x0010_0000 /* SYNCHRONIZE */).ok_or_else(last_err)?;
        // code 1 : Windows le relance de lui-même, avec les bons droits
        if unsafe { th::TerminateProcess(h.0, 1) } == 0 {
            return Err(last_err());
        }
        unsafe { th::WaitForSingleObject(h.0, 5000) };
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if ![0, avant].contains(&pid_bureau()) {
                return Ok(());
            }
        }
    }
    if is_elevated() {
        // lancé d'ici, tout le bureau aurait les droits admin
        return Err(tr!("rouvre Lookout sans les droits admin, puis réessaie").into());
    }
    let exe = std::path::Path::new(&std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join("explorer.exe");
    std::process::Command::new(exe).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Lance `exe` sans suivre la redirection IFEO : Windows l'ignore pour un programme lancé par un
/// débogueur, qu'on détache aussitôt. `RunAsInvoker` : sans question admin.
fn lancer_sans_redirection(exe: &std::path::Path, args: &str, options: u32) -> Result<Handle, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Diagnostics::Debug::{DebugActiveProcessStop, DebugSetProcessKillOnExit};
    let mut env: Vec<u16> = Vec::new();
    for (k, v) in std::env::vars_os().filter(|(k, _)| !k.eq_ignore_ascii_case("__COMPAT_LAYER")).chain([("__COMPAT_LAYER".into(), "RunAsInvoker".into())]) {
        env.extend(k.encode_wide());
        env.push('=' as u16);
        env.extend(v.encode_wide());
        env.push(0);
    }
    env.push(0);
    let mut si: th::STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<th::STARTUPINFOW>() as u32;
    let mut pi: th::PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let nom = wide(&exe.to_string_lossy());
    let mut ligne = wide(&format!("\"{}\" {args}", exe.display()));
    let options = options | th::DEBUG_ONLY_THIS_PROCESS | th::CREATE_UNICODE_ENVIRONMENT;
    let ok = unsafe { th::CreateProcessW(nom.as_ptr(), ligne.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, options, env.as_ptr().cast(), std::ptr::null(), &si, &mut pi) };
    if ok == 0 {
        return Err(last_err());
    }
    let _fil = Handle(pi.hThread);
    let process = Handle(pi.hProcess);
    unsafe {
        DebugSetProcessKillOnExit(0);
        if DebugActiveProcessStop(pi.dwProcessId) == 0 {
            let e = last_err();
            th::TerminateProcess(process.0, 1);
            return Err(e);
        }
        wm::AllowSetForegroundWindow(pi.dwProcessId);
    }
    Ok(process)
}

/// Le vrai Gestionnaire des tâches de Windows, même quand Lookout le remplace.
pub fn gestionnaire_windows() -> Result<(), String> {
    if cfg!(test) || socle::testmode::enabled() {
        return Err("test".into());
    }
    let exe = std::path::Path::new(&std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join(r"System32\Taskmgr.exe");
    lancer_sans_redirection(&exe, "", 0).map(|_| ())
}

/// Ramène devant la fenêtre d'un Lookout ouvert en admin, invisible pour `socle::instance` depuis une
/// instance normale. Faux s'il n'y en a pas, ou si Windows refuse.
pub fn ramener_admin() -> bool {
    struct Cherche {
        moi: u32,
        trouve: HWND,
    }
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> windows_sys::core::BOOL {
        let c = unsafe { &mut *(lp as *mut Cherche) };
        let mut titre = [0u16; 16];
        let n = unsafe { wm::GetWindowTextW(h, titre.as_mut_ptr(), 16) }.max(0) as usize;
        if String::from_utf16_lossy(&titre[..n]) != "Lookout" || unsafe { wm::IsWindowVisible(h) } == 0 {
            return 1;
        }

        let mut pid = 0u32;
        unsafe { wm::GetWindowThreadProcessId(h, &mut pid) };
        let nom = process_path(pid).map(|p| crate::qol::game_key(&p)).unwrap_or_default();
        let admin = pid != c.moi && ["lookout.exe", "vigie.exe"].contains(&nom.as_str()) && open(pid, th::PROCESS_QUERY_LIMITED_INFORMATION).and_then(|p| jeton(p.0, windows_sys::Win32::Security::TOKEN_QUERY)).and_then(|t| jeton_eleve(&t)) != Some(false);
        if admin {
            c.trouve = h;
            return 0;
        }
        1
    }
    let mut c = Cherche { moi: std::process::id(), trouve: std::ptr::null_mut() };
    unsafe { wm::EnumWindows(Some(cb), &mut c as *mut Cherche as LPARAM) };
    if c.trouve.is_null() {
        return false;
    }
    unsafe {
        if wm::IsIconic(c.trouve) != 0 {
            // une instance normale ne peut pas envoyer d'ordre à une fenêtre admin : Windows le fait
            wm::ShowWindowAsync(c.trouve, wm::SW_RESTORE);
        }
        wm::SetForegroundWindow(c.trouve) != 0
    }
}

/// `fenetre` et l'app au premier plan (un jeu en plein écran) sont-elles sur deux écrans différents ?
pub fn autre_ecran(fenetre: isize) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    let devant = unsafe { wm::GetForegroundWindow() };
    !devant.is_null() && unsafe { MonitorFromWindow(devant, MONITOR_DEFAULTTONEAREST) != MonitorFromWindow(fenetre as HWND, MONITOR_DEFAULTTONEAREST) }
}

/// Rien de cette fenêtre n'est visible : d'autres la recouvrent, ou elle est sur un autre bureau.
/// Points de contrôle tous les ~80 px. Une fenêtre translucide par-dessus ne cache rien : dans le doute, visible.
pub fn couverte(fenetre: isize) -> bool {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    let h = fenetre as HWND;
    let mut cloaked = 0u32;
    unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, (&mut cloaked as *mut u32).cast(), 4) };
    if cloaked != 0 {
        return true;
    }
    let mut r = RECT::default();
    if unsafe { wm::GetClientRect(h, &mut r) } == 0 || r.right < 20 || r.bottom < 20 {
        return false;
    }
    let mut o = POINT { x: 0, y: 0 };
    unsafe { windows_sys::Win32::Graphics::Gdi::ClientToScreen(h, &mut o) };
    let pas = |n: i32| (n / 80).clamp(2, 40);
    let (nx, ny) = (pas(r.right), pas(r.bottom));
    for iy in 0..=ny {
        for ix in 0..=nx {
            let p = POINT { x: o.x + 4 + (r.right - 8) * ix / nx, y: o.y + 4 + (r.bottom - 8) * iy / ny };
            let dessus = unsafe { wm::GetAncestor(wm::WindowFromPoint(p), wm::GA_ROOT) };
            // hors de tout écran : rien à voir à cet endroit
            if dessus.is_null() {
                continue;
            }
            if dessus == h || unsafe { wm::GetWindowLongW(dessus, wm::GWL_EXSTYLE) } as u32 & wm::WS_EX_LAYERED != 0 {
                return false;
            }
        }
    }
    true
}

/// PID de la fenêtre au premier plan.
pub fn foreground_pid() -> u32 {
    let mut pid = 0u32;
    unsafe { wm::GetWindowThreadProcessId(wm::GetForegroundWindow(), &mut pid) };
    pid
}

// ---------- Élévation et privilèges ----------
pub fn is_elevated() -> bool {
    static CACHE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| jeton(unsafe { th::GetCurrentProcess() }, windows_sys::Win32::Security::TOKEN_QUERY).and_then(|t| jeton_eleve(&t)).unwrap_or(false))
}

fn jeton(process: HANDLE, acces: u32) -> Option<Handle> {
    let mut tok: HANDLE = std::ptr::null_mut();
    (unsafe { th::OpenProcessToken(process, acces, &mut tok) } != 0).then_some(Handle(tok))
}

/// Ce jeton a-t-il les droits admin ? `None` si Windows refuse de répondre.
fn jeton_eleve(tok: &Handle) -> Option<bool> {
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TokenElevation};
    let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut n = 0u32;
    let ok = unsafe { GetTokenInformation(tok.0, TokenElevation, (&mut e as *mut TOKEN_ELEVATION).cast(), 4, &mut n) };
    (ok != 0).then_some(e.TokenIsElevated != 0)
}

pub fn enable_privilege(name: &str) -> bool {
    use windows_sys::Win32::Security::*;
    unsafe {
        let mut tok: HANDLE = std::ptr::null_mut();
        if th::OpenProcessToken(th::GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok) == 0 {
            return false;
        }
        let tok = Handle(tok);
        let mut luid = LUID::default();
        if LookupPrivilegeValueW(std::ptr::null(), wide(name).as_ptr(), &mut luid) == 0 {
            return false;
        }
        let tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }] };
        AdjustTokenPrivileges(tok.0, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut()) != 0
            && windows_sys::Win32::Foundation::GetLastError() == 0
    }
}

/// Relance l'exe avec l'invite UAC. Renvoie true si l'utilisateur a accepté.
pub fn run_elevated(args: &str, wait: bool) -> bool {
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    let Ok(exe) = std::env::current_exe() else { return false };
    let exe = wide(&exe.to_string_lossy());
    let verb = wide("runas");
    let params = wide(args);
    // appelé aussi depuis un fil de travail : ShellExecuteEx a besoin de COM sur son fil
    unsafe { windows_sys::Win32::System::Com::CoInitializeEx(std::ptr::null(), windows_sys::Win32::System::Com::COINIT_APARTMENTTHREADED as u32) };
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = exe.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = wm::SW_SHOWNORMAL;
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        return false;
    }
    if !info.hProcess.is_null() {
        let h = Handle(info.hProcess);
        if wait {
            unsafe { th::WaitForSingleObject(h.0, 15_000) };
        }
    }
    true
}

/// Vide la liste « en veille » (cache de fichiers) : la RAM redevient libre immédiatement. Admin requis.
pub fn purge_standby() -> Result<(), String> {
    if !is_elevated() {
        return Err(tr!("nécessite les droits admin").into());
    }
    enable_privilege("SeProfileSingleProcessPrivilege");
    let cmd: u32 = 4; // MemoryPurgeStandbyList
    let st = unsafe { NtSetSystemInformation(SYSTEM_MEMORY_LIST_INFORMATION, (&cmd as *const u32).cast(), 4) };
    if st < 0 { Err(tr!("refusé par Windows ({c})", c = format!("0x{st:08X}"))) } else { Ok(()) }
}

// ---------- Plan d'alimentation ----------
pub const HIGH_PERF: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";

fn guid_str(g: &windows_sys::core::GUID) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        g.data1, g.data2, g.data3, g.data4[0], g.data4[1], g.data4[2], g.data4[3], g.data4[4], g.data4[5], g.data4[6], g.data4[7]
    )
}

fn parse_guid(s: &str) -> Option<windows_sys::core::GUID> {
    let h: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if h.len() != 32 {
        return None;
    }
    let v = u128::from_str_radix(&h, 16).ok()?;
    Some(windows_sys::core::GUID::from_u128(v))
}

pub fn active_power_scheme() -> Option<String> {
    use windows_sys::Win32::System::Power::PowerGetActiveScheme;
    let mut p: *mut windows_sys::core::GUID = std::ptr::null_mut();
    if unsafe { PowerGetActiveScheme(std::ptr::null_mut(), &mut p) } != 0 || p.is_null() {
        return None;
    }
    let s = guid_str(unsafe { &*p });
    unsafe { windows_sys::Win32::Foundation::LocalFree(p.cast()) };
    Some(s)
}

pub fn set_power_scheme(guid: &str) -> Result<(), String> {
    use windows_sys::Win32::System::Power::PowerSetActiveScheme;
    let g = parse_guid(guid).ok_or(tr!("GUID invalide"))?;
    let r = unsafe { PowerSetActiveScheme(std::ptr::null_mut(), &g) };
    if r == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(r as i32).to_string()) }
}

/// Nom d'un plan tel que Windows l'affiche (« Ultimate Performance », « Utilisation normale »…),
/// lu par `PowerReadFriendlyName` : un appel d'API, aucun processus lancé.
pub fn power_label(guid: &str) -> Option<String> {
    use windows_sys::Win32::System::Power::PowerReadFriendlyName;
    let g = parse_guid(guid)?;
    let mut buf = [0u16; 256];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe { PowerReadFriendlyName(std::ptr::null_mut(), &g, std::ptr::null(), std::ptr::null(), buf.as_mut_ptr().cast(), &mut size) };
    (r == 0).then(|| from_wide(&buf)).filter(|s| !s.is_empty())
}

/// État minimal du processeur (%) sur secteur pour un plan (`PROCTHROTTLEMIN`).
pub fn proc_min_ac(guid: &str) -> Option<u32> {
    use windows_sys::Win32::System::Power::PowerReadACValueIndex;
    // GUID_PROCESSOR_SETTINGS_SUBGROUP, GUID_PROCESSOR_THROTTLE_MINIMUM
    let sub = windows_sys::core::GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
    let set = windows_sys::core::GUID::from_u128(0x893dee8e_2bef_41e0_89c6_b55d0929964c);
    let g = parse_guid(guid)?;
    let mut v = 0u32;
    (unsafe { PowerReadACValueIndex(std::ptr::null_mut(), &g, &sub, &set, &mut v) } == 0).then_some(v)
}

/// Plan actif : (GUID, nom, déjà « performances maximales » ?). Un seul passage, sans powercfg.
pub fn active_power_info() -> Option<(String, String, bool)> {
    let g = active_power_scheme()?;
    let label = power_label(&g).unwrap_or_else(|| g.clone());
    let l = label.to_lowercase();
    // « déjà au maximum » : GUID connus, sinon le réglage qui compte vraiment (état minimal du
    // processeur à 100 % sur secteur), et seulement en dernier recours le nom localisé
    let max = g == HIGH_PERF
        || g == "e9a42b02-d5df-448d-aa00-03f14749eb61"
        || proc_min_ac(&g) == Some(100)
        || ["ultimate", "optimal", "high perf", "élevées", "elevees", "maximal"].iter().any(|k| l.contains(k));
    Some((g, label, max))
}

pub fn power_scheme_name(guid: &str) -> String {
    if let Some(l) = power_label(guid) {
        return l;
    }
    match guid {
        HIGH_PERF => tr!("Performances élevées").into(),
        "381b4222-f694-41f0-9685-ff5bb260df2e" => tr!("Utilisation normale").into(),
        "a1841308-3541-4fab-bc81-f71556f20b4a" => tr!("Économie d’énergie").into(),
        "e9a42b02-d5df-448d-aa00-03f14749eb61" => tr!("Performances optimales").into(),
        g => format!("plan {}", &g[..8.min(g.len())]),
    }
}

// ---------- Remplacer le Gestionnaire des tâches (Ctrl+Maj+Échap) ----------
const IFEO: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";
/// À côté de « Debugger » : le Lookout de l'utilisateur, celui que la copie de Program Files ouvre.
/// Dans HKLM, donc impossible à changer sans droits admin.
const VRAI: &str = "LookoutExe";

fn valeur_ifeo(nom: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::*;
    let mut buf = [0u16; 1024];
    let mut n = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, wide(IFEO).as_ptr(), wide(nom).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut n) };
    (r == 0).then(|| from_wide(&buf))
}

fn poser_ifeo(nom: &str, v: &str) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::*;
    let v = wide(v);
    let r = unsafe { RegSetKeyValueW(HKEY_LOCAL_MACHINE, wide(IFEO).as_ptr(), wide(nom).as_ptr(), REG_SZ, v.as_ptr().cast(), (v.len() * 2) as u32) };
    if r == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(r as i32).to_string()) }
}

/// Valeur « Debugger » actuelle de taskmgr.exe (même technique que Process Explorer).
pub fn taskmgr_debugger() -> Option<String> {
    valeur_ifeo("Debugger")
}

/// Copie inscrite dans IFEO : `%ProgramFiles%\Lookout\Lookout.exe`. Un exe sous `C:\Dev\…\dist`
/// est modifiable sans droits admin : l'inscrire comme « débogueur » de taskmgr.exe ouvrirait une
/// porte (n'importe quel programme pourrait le remplacer et être lancé à la place du Gestionnaire).
pub fn taskmgr_target() -> Option<std::path::PathBuf> {
    std::env::var_os("ProgramFiles").map(|p| std::path::PathBuf::from(p).join("Lookout").join("Lookout.exe"))
}

fn meme_chemin(a: &std::path::Path, b: &std::path::Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// Le vrai Lookout noté dans HKLM, s'il existe et n'est pas la copie elle-même.
fn vrai_lookout(valeur: Option<String>, copie: &std::path::Path) -> Option<std::path::PathBuf> {
    let p = std::path::PathBuf::from(valeur?.trim().trim_matches('"'));
    let exe = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe"));
    (exe && p.is_absolute() && p.is_file() && !meme_chemin(&p, copie)).then_some(p)
}

/// Remplacement actif, mais posé par une version d'avant la passerelle (ou le vrai Lookout a été
/// déplacé) : Ctrl+Maj+Échap ouvre la copie, qui prend du retard à chaque mise à jour. Une seule
/// autorisation admin règle la question pour de bon. Deux lectures du registre.
pub fn passerelle_a_poser() -> bool {
    let (Some(t), Ok(me)) = (taskmgr_target(), std::env::current_exe()) else { return false };
    taskmgr_replaced() && !meme_chemin(&me, &t) && vrai_lookout(valeur_ifeo(VRAI), &t).is_none()
}

/// Copie de Program Files (ouverte par Ctrl+Maj+Échap) : ouvre le vrai Lookout et renvoie vrai. Faux :
/// ce n'est pas la copie, ou le vrai Lookout manque ou refuse de démarrer ; la copie s'affiche alors.
pub fn passerelle() -> bool {
    let (Some(t), Ok(me)) = (taskmgr_target(), std::env::current_exe()) else { return false };
    meme_chemin(&me, &t) && vrai_lookout(valeur_ifeo(VRAI), &t).is_some_and(|exe| ouvrir_sans_admin(&exe))
}

/// Ouvre `exe` **sans** droits admin. Windows donne à la copie ceux du Gestionnaire des tâches, sans
/// question ; le vrai Lookout est dans un dossier que tout programme peut modifier : l'ouvrir avec ces
/// droits les donnerait à n'importe qui. On prend le jeton de l'Explorateur ; à défaut, on refuse.
fn ouvrir_sans_admin(exe: &std::path::Path) -> bool {
    use windows_sys::Win32::Security::*;
    let dossier = exe.parent().map(|d| d.to_path_buf()).unwrap_or_default();
    if !is_elevated() {
        let Ok(c) = std::process::Command::new(exe).current_dir(dossier).spawn() else { return false };
        unsafe { wm::AllowSetForegroundWindow(c.id()) };
        return true;
    }
    let mut pid = 0u32;
    unsafe { wm::GetWindowThreadProcessId(wm::GetShellWindow(), &mut pid) };
    let Some(tok) = (pid != 0).then(|| open(pid, th::PROCESS_QUERY_LIMITED_INFORMATION)).flatten().and_then(|h| jeton(h.0, TOKEN_DUPLICATE | TOKEN_QUERY)) else { return false };
    if jeton_eleve(&tok) != Some(false) {
        return false;
    }
    let mut dup: HANDLE = std::ptr::null_mut();
    let acces = TOKEN_ASSIGN_PRIMARY | TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID;
    if unsafe { DuplicateTokenEx(tok.0, acces, std::ptr::null(), SecurityImpersonation, TokenPrimary, &mut dup) } == 0 {
        return false;
    }
    let dup = Handle(dup);
    let mut si: th::STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<th::STARTUPINFOW>() as u32;
    let mut pi: th::PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let nom = wide(&exe.to_string_lossy());
    let mut ligne = wide(&format!("\"{}\"", exe.display()));
    if unsafe { th::CreateProcessWithTokenW(dup.0, 0, nom.as_ptr(), ligne.as_mut_ptr(), 0, std::ptr::null(), wide(&dossier.to_string_lossy()).as_ptr(), &si, &mut pi) } == 0 {
        return false;
    }
    let _h = (Handle(pi.hProcess), Handle(pi.hThread));
    unsafe { wm::AllowSetForegroundWindow(pi.dwProcessId) };
    true
}

pub fn taskmgr_replaced() -> bool {
    taskmgr_debugger().is_some_and(|d| debugger_est_nous(&d))
}

/// Valeur « Debugger » posée par nous : la copie de Program Files, l'exe en cours, ou un
/// `Vigie.exe` d'avant le renommage (`%ProgramFiles%\Vigie\Vigie.exe`, `C:\Dev\vigie\dist\Vigie.exe`) :
/// l'option s'affiche alors activée et la décocher efface la valeur.
fn debugger_est_nous(d: &str) -> bool {
    let d = d.trim().trim_matches('"');
    let target = taskmgr_target().map(|t| t.to_string_lossy().into_owned()).unwrap_or_default();
    let me = std::env::current_exe().map(|m| m.to_string_lossy().into_owned()).unwrap_or_default();
    let ancien = std::path::Path::new(d).file_name().is_some_and(|f| f.eq_ignore_ascii_case("Vigie.exe"));
    d.eq_ignore_ascii_case(&target) || d.eq_ignore_ascii_case(&me) || ancien
}

/// Écrit ou efface la clé et la copie (droits admin).
fn set_taskmgr_direct(on: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::*;
    let target = taskmgr_target().ok_or(tr!("ProgramFiles introuvable"))?;
    if on {
        // copie dans Program Files (dossier protégé) : c'est elle qui est inscrite, et elle ouvre le vrai Lookout
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        std::fs::create_dir_all(target.parent().unwrap()).map_err(|e| format!("Program Files : {e}"))?;
        if !meme_chemin(&me, &target) {
            std::fs::copy(&me, &target).map_err(|e| tr!("copie vers {d} : {e}", d = target.display(), e = e))?;
            // lancé par l'ancien nom : noter celui qui reste
            let nouveau = me.with_file_name("Lookout.exe");
            poser_ifeo(VRAI, &if nouveau.is_file() { nouveau } else { me }.to_string_lossy())?;
        }
        return poser_ifeo("Debugger", &format!("\"{}\"", target.display()));
    }
    let r = unsafe { RegDeleteKeyValueW(HKEY_LOCAL_MACHINE, wide(IFEO).as_ptr(), wide("Debugger").as_ptr()) };
    unsafe { RegDeleteKeyValueW(HKEY_LOCAL_MACHINE, wide(IFEO).as_ptr(), wide(VRAI).as_ptr()) };
    let _ = std::fs::remove_file(&target);
    let _ = std::fs::remove_dir(target.parent().unwrap());
    if r == 0 || r == 2 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(r as i32).to_string()) }
}

/// Remplace le Gestionnaire des tâches, ou le rend. Bloque le temps de la question de Windows : jamais
/// sur le fil de la fenêtre. Au plus une question.
pub fn set_taskmgr(on: bool) -> Result<(), String> {
    if is_elevated() {
        return set_taskmgr_direct(on);
    }
    if !run_elevated(if on { "--set-taskmgr on" } else { "--set-taskmgr off" }, true) {
        return Err(tr!("autorisation administrateur refusée").into());
    }
    // Vérification vue de l'instance non élevée (et éventuellement virtualisée) : la clé HKLM et
    // la copie dans Program Files doivent être réelles, pas redirigées.
    let copie = taskmgr_target().map(|t| t.is_file()).unwrap_or(false);
    match (taskmgr_replaced() == on, !on || copie) {
        (true, true) => Ok(()),
        (false, _) => Err(tr!("la modification n’a pas été appliquée").into()),
        (true, false) => Err(tr!("clé écrite mais la copie dans Program Files est introuvable").into()),
    }
}

// ---------- Icônes des exe ----------
/// Icône de l'exe en RGBA (taille `px`), via le shell. Appelé hors du thread d'interface.
pub fn exe_icon(path: &str, large: bool) -> Option<(usize, usize, Vec<u8>)> {
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::Shell::{SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_SMALLICON, SHGetFileInfoW};
    let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let flags = SHGFI_ICON | if large { SHGFI_LARGEICON } else { SHGFI_SMALLICON };
    let r = unsafe { SHGetFileInfoW(wide(path).as_ptr(), 0, &mut info, std::mem::size_of::<SHFILEINFOW>() as u32, flags) };
    if r == 0 || info.hIcon.is_null() {
        return None;
    }
    let hicon = info.hIcon;
    let out = unsafe {
        let mut ii: wm::ICONINFO = std::mem::zeroed();
        if wm::GetIconInfo(hicon, &mut ii) == 0 {
            wm::DestroyIcon(hicon);
            return None;
        }
        let mut bm: BITMAP = std::mem::zeroed();
        GetObjectW(ii.hbmColor as _, std::mem::size_of::<BITMAP>() as i32, (&mut bm as *mut BITMAP).cast());
        let (w, h) = (bm.bmWidth.max(0) as usize, bm.bmHeight.max(0) as usize);
        let mut res = None;
        if w > 0 && h > 0 && !ii.hbmColor.is_null() {
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w as i32;
            bmi.bmiHeader.biHeight = -(h as i32);
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            let mut px = vec![0u8; w * h * 4];
            let dc = GetDC(std::ptr::null_mut());
            let n = GetDIBits(dc, ii.hbmColor, 0, h as u32, px.as_mut_ptr().cast(), &mut bmi, DIB_RGB_COLORS);
            // masque (icônes anciennes sans alpha)
            let has_alpha = px.chunks_exact(4).any(|c| c[3] != 0);
            if !has_alpha && !ii.hbmMask.is_null() {
                let mut mask = vec![0u8; w * h * 4];
                GetDIBits(dc, ii.hbmMask, 0, h as u32, mask.as_mut_ptr().cast(), &mut bmi, DIB_RGB_COLORS);
                for (c, m) in px.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                    c[3] = if m[0] == 0 { 255 } else { 0 };
                }
            }
            ReleaseDC(std::ptr::null_mut(), dc);
            if n > 0 {
                for c in px.chunks_exact_mut(4) {
                    c.swap(0, 2); // BGRA → RGBA
                }
                res = Some((w, h, px));
            }
        }
        if !ii.hbmColor.is_null() {
            DeleteObject(ii.hbmColor as _);
        }
        if !ii.hbmMask.is_null() {
            DeleteObject(ii.hbmMask as _);
        }
        wm::DestroyIcon(hicon);
        res
    };
    out
}

// ---------- Ouvrir / divers ----------
/// Files (anciennement Explorateur) s'il est là, sinon l'explorateur de Windows.
pub fn find_explorateur() -> Option<std::path::PathBuf> {
    socle::voisines::trouver(&["explorateur"], &["Files.exe", "Explorateur.exe"])
}

pub fn open_location(path: &str) {
    let p = std::path::Path::new(path);
    let dir = p.parent().map(|d| d.to_path_buf()).unwrap_or_default();
    if let Some(ex) = find_explorateur() {
        if std::process::Command::new(ex).arg(&dir).spawn().is_ok() {
            return;
        }
    }
    let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{path}")).spawn();
}

/// Lance une commande sans fenêtre console et attend sa fin.
pub fn run_hidden(exe: &str, args: &[&str]) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let o = std::process::Command::new(exe).args(args).creation_flags(0x0800_0000).output().map_err(|e| e.to_string())?;
    if o.status.success() { Ok(texte_console(&o.stdout)) } else { Err(texte_console(&o.stderr).trim().to_string()) }
}

/// Sortie d'un outil Windows : UTF-8 (docker), UTF-16 (wsl), sinon la page de code de la console
/// (schtasks, powercfg : accents compris).
fn texte_console(b: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{CP_OEMCP, MultiByteToWideChar};
    if b.len() >= 2 && b.len() % 2 == 0 && b.iter().skip(1).step_by(2).filter(|&&c| c == 0).count() * 4 > b.len() {
        let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&w).trim_start_matches('\u{FEFF}').to_string();
    }
    if let Ok(s) = std::str::from_utf8(b) {
        return s.to_string();
    }
    let mut w = vec![0u16; b.len()];
    let n = unsafe { MultiByteToWideChar(CP_OEMCP, 0, b.as_ptr(), b.len() as i32, w.as_mut_ptr(), w.len() as i32) };
    String::from_utf16_lossy(&w[..n.max(0) as usize])
}

/// Un jeu ou une app tourne en plein écran (D3D exclusif, ou mode « occupé » / présentation) :
/// Vigie se comporte alors comme une fenêtre réduite (mesures espacées, aucune image).
pub fn fullscreen_app() -> bool {
    use windows_sys::Win32::UI::Shell::{QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
    let mut st = 0;
    (unsafe { SHQueryUserNotificationState(&mut st) } == 0) && matches!(st, QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
}

/// `%APPDATA%` (Roaming) sans dépendance supplémentaire.
pub fn appdata() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA").map(std::path::PathBuf::from)
}

pub fn current_session() -> u32 {
    let mut s = 0u32;
    unsafe { windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(th::GetCurrentProcessId(), &mut s) };
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn ports_listed() {
        let m = super::ports();
        eprintln!("{} pids, ex: {:?}", m.len(), m.iter().take(3).collect::<Vec<_>>());
        assert!(!m.is_empty());
    }

    /// Option « remplacer le Gestionnaire » posée avant le renommage : vue comme active.
    #[test]
    fn debugger_ancien_vigie() {
        assert!(super::debugger_est_nous(r#""C:\Dev\vigie\dist\Vigie.exe""#));
        assert!(super::debugger_est_nous(r#""C:\Program Files\Vigie\Vigie.exe""#));
        if let Some(t) = super::taskmgr_target() {
            assert!(super::debugger_est_nous(&format!("\"{}\"", t.display())));
        }
        assert!(!super::debugger_est_nous(r#""C:\Tools\procexp64.exe""#));
    }

    /// Passerelle : le vrai Lookout seulement s'il existe encore et n'est pas la copie (sinon elle
    /// s'ouvrirait sans fin). Rien n'est lu ni écrit dans le registre.
    #[test]
    fn passerelle_vers_le_vrai_lookout() {
        use super::vrai_lookout as v;
        let moi = std::env::current_exe().unwrap();
        let copie = std::path::Path::new(r"C:\Program Files\Lookout\Lookout.exe");
        let s = |p: &std::path::Path| Some(p.to_string_lossy().into_owned());
        assert_eq!(v(s(&moi), copie), Some(moi.clone()));
        assert_eq!(v(Some(format!("\"{}\"", moi.display())), copie), Some(moi.clone()));
        assert_eq!(v(s(&moi), std::path::Path::new(&moi.to_string_lossy().to_uppercase())), None, "la copie elle-même");
        assert_eq!(v(Some(r"C:\nexiste\pas\Lookout.exe".into()), copie), None);
        assert_eq!(v(s(moi.parent().unwrap()), copie), None, "un dossier");
        assert_eq!(v(None, copie), None);
        assert!(!super::passerelle(), "ce programme n'est pas la copie de Program Files");
    }

    /// Le programme lancé en contournant la redirection vit sa vie une fois détaché. Jetable, sans fenêtre.
    #[test]
    fn lance_puis_detache() {
        let cmd = std::path::Path::new(r"C:\Windows\System32\cmd.exe");
        let h = super::lancer_sans_redirection(cmd, "/d /c if \"%__COMPAT_LAYER%\"==\"RunAsInvoker\" (exit 7) else (exit 1)", 0x0800_0000).unwrap();
        let mut code = 0u32;
        unsafe {
            assert_eq!(super::th::WaitForSingleObject(h.0, 10_000), 0, "toujours bloqué par le débogueur");
            super::th::GetExitCodeProcess(h.0, &mut code);
        }
        assert_eq!(code, 7);
    }

    /// « Exécuter » : programme et arguments séparés. Rien n'est lancé dans les tests.
    #[test]
    fn ligne_a_executer() {
        let e = |l: &str| super::executer(l).unwrap_err();
        assert_eq!(e("notepad  C:\\a b.txt"), "notepad|C:\\a b.txt");
        assert_eq!(e(r#" "C:\x y\z.exe" -v "#), r"C:\x y\z.exe|-v");
        assert_eq!(e(r"%SystemRoot%\System32"), format!(r"{}\System32|", std::env::var("SystemRoot").unwrap()));
        assert_eq!(e("ms-settings:display"), "ms-settings:display|");
    }

    /// Accents : UTF-8, UTF-16 et page de code de la console.
    #[test]
    fn sorties_des_outils_windows() {
        use super::texte_console as t;
        assert_eq!(t("tâche".as_bytes()), "tâche");
        assert_eq!(t(&"arrêt\r\n".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()), "arrêt\r\n");
        // « é » vaut 0x82 dans les pages 437 et 850, celles des consoles d'Europe de l'Ouest
        if matches!(unsafe { windows_sys::Win32::Globalization::GetOEMCP() }, 437 | 850 | 858) {
            assert_eq!(t(b"T\x82l\x82m\x82trie"), "Télémétrie");
        }
        assert_eq!(t(b""), "");
    }

    /// Une fenêtre sans titre compte, une bulle ou un calque non.
    #[test]
    fn fenetres_sans_titre() {
        use super::{vraie_fenetre as v, wm};
        assert!(v(0, 800, 600) && v(wm::WS_EX_APPWINDOW, 400, 300));
        assert!(!v(wm::WS_EX_TOOLWINDOW, 800, 600) && !v(wm::WS_EX_LAYERED | wm::WS_EX_TRANSPARENT, 1920, 1080));
        assert!(!v(0, 1, 1) && !v(0, 90, 24));
    }

    /// « Fermer proprement » : ni un PID réutilisé, ni un programme sans fenêtre visible.
    #[test]
    fn fermer_verifie_le_processus() {
        let moi = std::process::id();
        let ct = super::query_processes(&mut Vec::new()).into_iter().find(|r| r.pid == moi).unwrap().create_time;
        assert!(super::close_gracefully(moi, ct + 1).is_err());
        assert_eq!(super::close_gracefully(moi, ct), Ok(false));
    }

    /// Un client connecté à un port en écoute est vu, et disparaît avec la connexion.
    #[test]
    fn clients_connectes() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let moi = std::process::id();
        let port = l.local_addr().unwrap().port();
        assert!(super::reseau(false).0[&moi].iter().any(|p| p.tcp && p.port == port && p.local_only));
        let c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let (s, _) = l.accept().unwrap();
        assert!(super::reseau(false).1.contains(&moi));
        drop((c, s));
        assert!(super::reseau(false).0.values().flatten().all(|p| p.tcp), "UDP seulement sur demande");
    }

    /// Renommage Vigie → Lookout : profil factice aux anciens noms, migré comme au premier démarrage.
    #[test]
    fn migration_vers_lookout() {
        let r = std::env::temp_dir().join(format!("lookout-renommage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&r);
        let (roaming, local) = (r.join("Roaming"), r.join("Local"));
        let fichiers = [("settings.json", "{\"langue\":\"fr\"}"), ("journal.jsonl", "{\"t\":1}\n{\"t\":2}\n"), ("releve.json", "[]"), ("veille.json", "{}"), ("mode-jeu.json", "{}")];
        std::fs::create_dir_all(roaming.join("Vigie")).unwrap();
        for (f, c) in fichiers {
            std::fs::write(roaming.join("Vigie").join(f), c).unwrap();
        }
        std::fs::create_dir_all(local.join("Vigie").join("fonds")).unwrap();
        std::fs::write(local.join("Vigie").join("fonds").join("a.png"), [1u8, 2, 3]).unwrap();
        assert_eq!(socle::paths::migrer_dans(&[roaming.clone(), local.clone()], "Vigie", "Lookout"), socle::paths::Migration::Faite);
        for (f, c) in fichiers {
            assert_eq!(std::fs::read_to_string(roaming.join("Lookout").join(f)).unwrap(), c);
        }
        assert_eq!(std::fs::read(local.join("Lookout").join("fonds").join("a.png")).unwrap(), [1u8, 2, 3]);
        assert!(roaming.join("Vigie.migre").is_dir() && local.join("Vigie.migre").is_dir() && !roaming.join("Vigie").exists());
        let _ = std::fs::remove_dir_all(&r);
    }
}

#[cfg(test)]
mod action_tests {
    use super::*;
    #[test]
    fn suspend_priority_kill() {
        let _verrou = crate::TEST_PROCESSUS.lock().unwrap_or_else(|e| e.into_inner());
        let mut child = crate::jetable("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let pid = child.id();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let ct = query_processes(&mut Vec::new()).into_iter().find(|r| r.pid == pid).unwrap().create_time;
        assert!(!windows().contains_key(&pid), "un processus de test ne doit jamais ouvrir de console visible");
        suspend(pid, ct, true).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let mut buf = Vec::new();
        let r = query_processes(&mut buf).into_iter().find(|r| r.pid == pid).unwrap();
        assert!(r.suspended, "devrait être suspendu");
        suspend(pid, ct, false).unwrap();
        // mode efficacité : posé, lu, puis rendu tel quel (priorité comprise)
        let prio = |buf: &mut Vec<u8>| Prio::from_base(query_processes(buf).into_iter().find(|r| r.pid == pid).unwrap().base_prio);
        set_priority(pid, ct, Prio::Normal).unwrap();
        // lancé dans un groupe de processus à priorité imposée (`fond`), rien ne peut la changer
        let libre = prio(&mut buf) == Prio::Normal;
        assert!(!eco_actif(pid));
        set_eco(pid, ct, true).unwrap();
        assert!(eco_actif(pid));
        assert!(!libre || prio(&mut buf) == Prio::Idle);
        set_eco(pid, ct, false).unwrap();
        assert!(!eco_actif(pid));
        assert!(!libre || prio(&mut buf) == Prio::Normal, "la priorité d'avant doit revenir");
        assert!(set_eco(pid, ct + 1, true).is_err(), "un PID réutilisé doit être refusé");
        set_priority(pid, ct, Prio::BelowNormal).unwrap();
        assert!(kill(pid, ct + 1).is_err(), "un PID réutilisé doit être refusé");
        let r = query_processes(&mut buf).into_iter().find(|r| r.pid == pid).unwrap();
        assert!(!r.suspended);
        assert_eq!(Prio::from_base(r.base_prio), Prio::BelowNormal);
        assert!(process_path(pid).unwrap().to_lowercase().ends_with("ping.exe"));
        assert!(process_cmdline(pid).unwrap().contains("127.0.0.1"));
        kill(pid, ct).unwrap();
        assert!(child.wait().is_ok());
    }
}

/// Attend qu'un processus de test ait pris cette mémoire (PC chargé : plus de quatre secondes) ; rend
/// sa date de création.
#[cfg(test)]
fn attendre_memoire(pid: u32, octets: u64) -> i64 {
    let t0 = std::time::Instant::now();
    loop {
        let r = query_processes(&mut Vec::new()).into_iter().find(|r| r.pid == pid).unwrap();
        if r.private_ws >= octets || t0.elapsed() > std::time::Duration::from_secs(40) {
            std::thread::sleep(std::time::Duration::from_millis(500));
            return r.create_time;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(test)]
mod trim_tests {
    #[test]
    fn trim_frees_working_set() {
        let _verrou = crate::TEST_PROCESSUS.lock().unwrap_or_else(|e| e.into_inner());
        // un processus qui touche ~100 Mo puis attend
        let mut child = crate::jetable("powershell")
            .args(["-NoProfile", "-Command", "$b = New-Object byte[] 100000000; for($i=0;$i -lt $b.Length;$i+=4096){$b[$i]=1}; Start-Sleep 60"])
            .spawn()
            .unwrap();
        let ct = super::attendre_memoire(child.id(), 95 << 20);
        let freed = super::trim(child.id(), ct).unwrap();
        eprintln!("libéré {} Mo", freed >> 20);
        let _ = super::kill(child.id(), ct);
        let _ = child.wait();
        assert!(freed > 50 << 20);
    }
}

#[cfg(test)]
mod reveil_tests {
    #[test]
    fn trim_then_prefetch() {
        let _verrou = crate::TEST_PROCESSUS.lock().unwrap_or_else(|e| e.into_inner());
        let mut child = crate::jetable("powershell")
            .args(["-NoProfile", "-Command", "$b = New-Object byte[] 100000000; for($i=0;$i -lt $b.Length;$i+=4096){$b[$i]=1}; Start-Sleep 60"])
            .spawn()
            .unwrap();
        let ct = super::attendre_memoire(child.id(), 95 << 20);
        let freed = super::trim(child.id(), ct).unwrap();
        let asked = super::prefetch(child.id(), ct).unwrap();
        eprintln!("veille {} Mo, préchargement demandé {} Mo", freed >> 20, asked >> 20);
        let _ = super::kill(child.id(), ct);
        let _ = child.wait();
        assert!(asked > 90 << 20);
    }
}
