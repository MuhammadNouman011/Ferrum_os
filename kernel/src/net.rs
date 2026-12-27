//! Networking: PCI bus scan, a Realtek RTL8139 network card driver, and the
//! smoltcp TCP/IP stack on top of it.
//!
//!   PCI scan  -> find the card, turn on bus mastering (DMA)
//!   RTL8139   -> receive ring buffer + 4 transmit buffers in physical memory
//!   smoltcp   -> Ethernet, ARP, IPv4, ICMP, UDP, DNS, TCP
//!   here      -> DNS lookup, ping, TCP connect/scan, HTTP GET
//!
//! QEMU's "user" network gives us a free NAT router at 10.0.2.2 and a DNS
//! server at 10.0.2.3; Ferrum takes the address 10.0.2.15.
//!
//! Every packet in and out passes the firewall in `security.rs`.

use crate::security;
use crate::sync::IrqMutex;
use crate::{interrupts, memory, task};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{self, Device, DeviceCapabilities, Medium};
use smoltcp::socket::{dns, icmp, tcp};
use smoltcp::time::Instant;
use smoltcp::wire::{
    EthernetAddress, HardwareAddress, Icmpv4Packet, Icmpv4Repr, IpAddress, IpCidr, Ipv4Address,
};
use x86_64::instructions::port::Port;
use x86_64::PhysAddr;

pub static UP: AtomicBool = AtomicBool::new(false);
pub static RX_PACKETS: AtomicU64 = AtomicU64::new(0);
pub static TX_PACKETS: AtomicU64 = AtomicU64::new(0);
pub static RX_BYTES: AtomicU64 = AtomicU64::new(0);
pub static TX_BYTES: AtomicU64 = AtomicU64::new(0);

pub const MY_IP: [u8; 4] = [10, 0, 2, 15];
pub const GATEWAY: [u8; 4] = [10, 0, 2, 2];
pub const DNS_SERVER: [u8; 4] = [10, 0, 2, 3];

// ======================================================================================
// PCI
// ======================================================================================

fn pci_read(bus: u8, dev: u8, func: u8, off: u8) -> u32 {
    let addr = 0x8000_0000u32 | (bus as u32) << 16 | (dev as u32) << 11 | (func as u32) << 8 | (off as u32 & 0xfc);
    unsafe {
        Port::<u32>::new(0xcf8).write(addr);
        Port::<u32>::new(0xcfc).read()
    }
}

fn pci_write(bus: u8, dev: u8, func: u8, off: u8, val: u32) {
    let addr = 0x8000_0000u32 | (bus as u32) << 16 | (dev as u32) << 11 | (func as u32) << 8 | (off as u32 & 0xfc);
    unsafe {
        Port::<u32>::new(0xcf8).write(addr);
        Port::<u32>::new(0xcfc).write(val);
    }
}

#[derive(Clone, Copy)]
pub struct PciDevice {
    pub bus: u8,
    pub dev: u8,
    pub func: u8,
    pub vendor: u16,
    pub device: u16,
    pub class: u8,
    pub subclass: u8,
}

impl PciDevice {
    pub fn kind(&self) -> &'static str {
        match (self.class, self.subclass) {
            (0x01, 0x01) => "IDE controller",
            (0x01, 0x06) => "SATA controller",
            (0x01, _) => "storage controller",
            (0x02, _) => "network controller",
            (0x03, _) => "display controller",
            (0x04, _) => "multimedia device",
            (0x06, 0x00) => "host bridge",
            (0x06, 0x01) => "ISA bridge",
            (0x06, 0x80) => "bridge",
            (0x06, _) => "bridge",
            (0x0c, 0x03) => "USB controller",
            (0x0c, _) => "serial bus controller",
            _ => "device",
        }
    }

    pub fn vendor_name(&self) -> &'static str {
        match self.vendor {
            0x8086 => "Intel",
            0x10ec => "Realtek",
            0x1234 => "QEMU",
            0x1af4 => "Red Hat (virtio)",
            0x1022 => "AMD",
            0x10de => "NVIDIA",
            _ => "unknown vendor",
        }
    }
}

/// Every device on PCI bus 0..8 (enough for QEMU and most PCs).
/// The programming interface byte (tells UHCI, OHCI, EHCI and xHCI apart).
pub fn pci_prog_if(d: &PciDevice) -> u8 {
    (pci_read(d.bus, d.dev, d.func, 8) >> 8) as u8
}

/// The I/O port base in BAR `n`; turns on I/O space and bus mastering.
pub fn pci_io_bar(d: &PciDevice, n: u8) -> u16 {
    let cmd = pci_read(d.bus, d.dev, d.func, 0x04);
    pci_write(d.bus, d.dev, d.func, 0x04, cmd | 0x5);
    (pci_read(d.bus, d.dev, d.func, 0x10 + n * 4) & !3) as u16
}

/// Writes 16 bits of configuration space.
pub fn pci_write16(d: &PciDevice, off: u8, val: u16) {
    let old = pci_read(d.bus, d.dev, d.func, off & !3);
    let shift = (off & 2) * 8;
    let new = (old & !(0xFFFF << shift)) | (val as u32) << shift;
    pci_write(d.bus, d.dev, d.func, off & !3, new);
}

/// The I/O port bases in BAR0 and BAR1 of a device; turns on I/O space and bus mastering.
pub fn pci_io_bars(d: &PciDevice) -> (u16, u16) {
    let cmd = pci_read(d.bus, d.dev, d.func, 0x04);
    pci_write(d.bus, d.dev, d.func, 0x04, cmd | 0x5);
    let bar = |off| (pci_read(d.bus, d.dev, d.func, off) & !3) as u16;
    (bar(0x10), bar(0x14))
}

pub fn pci_scan() -> Vec<PciDevice> {
    let mut out = Vec::new();
    for bus in 0..8u8 {
        for dev in 0..32u8 {
            for func in 0..8u8 {
                let id = pci_read(bus, dev, func, 0);
                let vendor = id as u16;
                if vendor == 0xffff {
                    if func == 0 {
                        break;
                    }
                    continue;
                }
                let class = pci_read(bus, dev, func, 8);
                out.push(PciDevice {
                    bus,
                    dev,
                    func,
                    vendor,
                    device: (id >> 16) as u16,
                    class: (class >> 24) as u8,
                    subclass: (class >> 16) as u8,
                });
                // single-function device: skip the other functions
                if func == 0 && pci_read(bus, dev, 0, 0x0c) >> 16 & 0x80 == 0 {
                    break;
                }
            }
        }
    }
    out
}

// ======================================================================================
// RTL8139 driver
// ======================================================================================

const RX_BUF: usize = 8192;
/// The card may write a packet past the end of the ring (WRAP mode), so the
/// buffer has 16 bytes of header room plus one full packet of slack.
const RX_ALLOC: usize = RX_BUF + 16 + 1536 + 4096;

struct Rtl8139 {
    io: u16,
    mac: [u8; 6],
    rx_phys: u64,
    rx_off: usize,
    tx_phys: [u64; 4],
    tx_next: usize,
}

impl Rtl8139 {
    fn out8(&self, r: u16, v: u8) {
        unsafe { Port::<u8>::new(self.io + r).write(v) }
    }
    fn out16(&self, r: u16, v: u16) {
        unsafe { Port::<u16>::new(self.io + r).write(v) }
    }
    fn out32(&self, r: u16, v: u32) {
        unsafe { Port::<u32>::new(self.io + r).write(v) }
    }
    fn in8(&self, r: u16) -> u8 {
        unsafe { Port::<u8>::new(self.io + r).read() }
    }
    fn in16(&self, r: u16) -> u16 {
        unsafe { Port::<u16>::new(self.io + r).read() }
    }
    fn in32(&self, r: u16) -> u32 {
        unsafe { Port::<u32>::new(self.io + r).read() }
    }

    fn mem(phys: u64) -> *mut u8 {
        memory::phys_to_virt(PhysAddr::new(phys)).as_mut_ptr()
    }

    fn init(pci: &PciDevice) -> Option<Rtl8139> {
        // BAR0 is the I/O port base
        let bar0 = pci_read(pci.bus, pci.dev, pci.func, 0x10);
        if bar0 & 1 == 0 {
            return None;
        }
        let io = (bar0 & !3) as u16;
        // enable I/O space + bus mastering (the card writes RAM itself)
        let cmd = pci_read(pci.bus, pci.dev, pci.func, 0x04);
        pci_write(pci.bus, pci.dev, pci.func, 0x04, cmd | 0x5);

        let rx_frames = RX_ALLOC.div_ceil(4096);
        let rx_phys = memory::alloc_contiguous(rx_frames)?.as_u64();
        let mut tx_phys = [0u64; 4];
        for t in tx_phys.iter_mut() {
            *t = memory::alloc_contiguous(1)?.as_u64();
        }
        let mut nic = Rtl8139 { io, mac: [0; 6], rx_phys, rx_off: 0, tx_phys, tx_next: 0 };

        nic.out8(0x52, 0x00); // CONFIG1: power on
        nic.out8(0x37, 0x10); // software reset
        // interrupts are still off during boot, so count loops instead of ticks
        let mut spins = 0u32;
        while nic.in8(0x37) & 0x10 != 0 {
            spins += 1;
            if spins > 10_000_000 {
                return None;
            }
            core::hint::spin_loop();
        }
        for i in 0..6 {
            nic.mac[i] = nic.in8(i as u16);
        }
        nic.out32(0x30, rx_phys as u32); // RBSTART
        nic.out16(0x3c, 0x0000); // IMR: no interrupts, we poll
        // RCR: accept broadcast + multicast + packets for our MAC, WRAP mode
        nic.out32(0x44, 0x2 | 0x4 | 0x8 | 0x80);
        nic.out8(0x37, 0x0c); // receiver + transmitter on
        Some(nic)
    }

    /// One received Ethernet frame, if any.
    fn recv(&mut self) -> Option<Vec<u8>> {
        // CR bit 0 = buffer empty
        if self.in8(0x37) & 1 != 0 {
            let isr = self.in16(0x3e);
            if isr != 0 {
                self.out16(0x3e, isr);
            }
            return None;
        }
        let base = Self::mem(self.rx_phys);
        let (status, len) = unsafe {
            let p = base.add(self.rx_off);
            let status = u16::from_le_bytes([*p, *p.add(1)]);
            let len = u16::from_le_bytes([*p.add(2), *p.add(3)]) as usize;
            (status, len)
        };
        let ok = status & 1 != 0 && (64..=1522).contains(&len);
        let frame = if ok {
            let mut v = vec![0u8; len - 4]; // drop the CRC
            unsafe { core::ptr::copy_nonoverlapping(base.add(self.rx_off + 4), v.as_mut_ptr(), len - 4) };
            Some(v)
        } else {
            None
        };
        if !ok && !(status & 1 != 0) {
            // corrupted ring: reset the receiver
            self.out8(0x37, 0x04);
            self.out8(0x37, 0x0c);
            self.rx_off = 0;
            self.out16(0x38, (RX_BUF as u16).wrapping_sub(16));
            return None;
        }
        self.rx_off = (self.rx_off + len + 4 + 3) & !3;
        self.rx_off %= RX_BUF;
        self.out16(0x38, (self.rx_off as u16).wrapping_sub(16)); // CAPR
        let isr = self.in16(0x3e);
        if isr != 0 {
            self.out16(0x3e, isr);
        }
        frame
    }

    fn send(&mut self, data: &[u8]) {
        let i = self.tx_next;
        let tsd = 0x10 + i as u16 * 4;
        // wait until the card has finished with this buffer (OWN bit 13)
        let start = interrupts::ticks();
        while self.in32(tsd) & (1 << 13) == 0 && self.in32(tsd) & 0x1fff != 0 {
            if interrupts::ticks() - start > 50 {
                break;
            }
            core::hint::spin_loop();
        }
        let len = data.len().min(1792);
        unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), Self::mem(self.tx_phys[i]), len) };
        self.out32(0x20 + i as u16 * 4, self.tx_phys[i] as u32); // TSAD
        self.out32(tsd, len.max(60) as u32); // size; clearing OWN starts sending
        self.tx_next = (i + 1) % 4;
    }
}

// ---- firewall hook: look inside IPv4 packets --------------------------------------------

/// (remote ip, remote port) of an Ethernet frame, if it carries IPv4.
fn peek(frame: &[u8], incoming: bool) -> Option<([u8; 4], Option<u16>)> {
    if frame.len() < 34 || frame[12] != 0x08 || frame[13] != 0x00 {
        return None;
    }
    let ip = &frame[14..];
    let ihl = (ip[0] & 0xf) as usize * 4;
    let (src, dst) = ([ip[12], ip[13], ip[14], ip[15]], [ip[16], ip[17], ip[18], ip[19]]);
    let remote = if incoming { src } else { dst };
    let proto = ip[9];
    let port = if (proto == 6 || proto == 17) && ip.len() >= ihl + 4 {
        let l4 = &ip[ihl..];
        let (sp, dp) = (u16::from_be_bytes([l4[0], l4[1]]), u16::from_be_bytes([l4[2], l4[3]]));
        Some(if incoming { sp } else { dp })
    } else {
        None
    };
    Some((remote, port))
}

// ---- smoltcp device glue ------------------------------------------------------------

struct Nic(Rtl8139);

struct RxTok(Vec<u8>);
struct TxTok<'a>(&'a mut Rtl8139);

impl phy::RxToken for RxTok {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl<'a> phy::TxToken for TxTok<'a> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut buf = vec![0u8; len];
        let r = f(&mut buf);
        let allowed = match peek(&buf, false) {
            Some((ip, port)) => security::firewall_check(ip, port),
            None => true,
        };
        if allowed {
            self.0.send(&buf);
            TX_PACKETS.fetch_add(1, Ordering::Relaxed);
            TX_BYTES.fetch_add(len as u64, Ordering::Relaxed);
        }
        r
    }
}

impl Device for Nic {
    type RxToken<'a> = RxTok where Self: 'a;
    type TxToken<'a> = TxTok<'a> where Self: 'a;

    fn receive(&mut self, _t: Instant) -> Option<(RxTok, TxTok<'_>)> {
        loop {
            let frame = self.0.recv()?;
            RX_PACKETS.fetch_add(1, Ordering::Relaxed);
            RX_BYTES.fetch_add(frame.len() as u64, Ordering::Relaxed);
            if let Some((ip, port)) = peek(&frame, true) {
                if !security::firewall_check(ip, port) {
                    continue; // dropped by the firewall
                }
            }
            return Some((RxTok(frame), TxTok(&mut self.0)));
        }
    }

    fn transmit(&mut self, _t: Instant) -> Option<TxTok<'_>> {
        Some(TxTok(&mut self.0))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.max_transmission_unit = 1514;
        c.medium = Medium::Ethernet;
        c
    }
}

// ======================================================================================
// The stack
// ======================================================================================

struct Stack {
    nic: Nic,
    iface: Interface,
    sockets: SocketSet<'static>,
    dns: SocketHandle,
    mac: [u8; 6],
}

static NET: IrqMutex<Option<Stack>> = IrqMutex::new(None);
static NIC_NAME: spin::Mutex<&'static str> = spin::Mutex::new("none");

fn now() -> Instant {
    Instant::from_millis(interrupts::ticks() as i64)
}

fn ip(a: [u8; 4]) -> Ipv4Address {
    Ipv4Address::new(a[0], a[1], a[2], a[3])
}

/// Finds the network card and brings the network up. Returns a status line.
pub fn init() -> Result<String, &'static str> {
    let devs = pci_scan();
    let Some(pci) = devs.iter().find(|d| d.vendor == 0x10ec && d.device == 0x8139) else {
        return Err("no RTL8139 network card (start QEMU with -nic user,model=rtl8139)");
    };
    let card = Rtl8139::init(pci).ok_or("network card did not respond")?;
    let mac = card.mac;
    let mut nic = Nic(card);
    let mut config = Config::new(HardwareAddress::Ethernet(EthernetAddress(mac)));
    config.random_seed = crate::time::rdtsc();
    let mut iface = Interface::new(config, &mut nic, now());
    iface.update_ip_addrs(|a| {
        let _ = a.push(IpCidr::new(IpAddress::Ipv4(ip(MY_IP)), 24));
    });
    let _ = iface.routes_mut().add_default_ipv4_route(ip(GATEWAY));
    let mut sockets = SocketSet::new(Vec::new());
    let dns_sock = dns::Socket::new(&[IpAddress::Ipv4(ip(DNS_SERVER))], Vec::new());
    let dns = sockets.add(dns_sock);
    *NET.lock() = Some(Stack { nic, iface, sockets, dns, mac });
    *NIC_NAME.lock() = "Realtek RTL8139";
    UP.store(true, Ordering::Relaxed);
    security::log(security::Level::Info, "Network up: 10.0.2.15 via 10.0.2.2 (firewall on)");
    Ok(alloc::format!(
        "RTL8139 {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}, 10.0.2.15/24",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    ))
}

pub fn mac() -> Option<[u8; 6]> {
    NET.lock().as_ref().map(|s| s.mac)
}

pub fn nic_name() -> &'static str {
    *NIC_NAME.lock()
}

/// Runs the stack once: moves packets between the card and the sockets.
pub fn poll() {
    let mut g = NET.lock();
    if let Some(s) = g.as_mut() {
        let t = now();
        s.iface.poll(t, &mut s.nic, &mut s.sockets);
    }
}

/// The "netd" process: keeps the stack alive (ARP replies, TCP timers).
pub fn daemon() {
    loop {
        poll();
        task::sleep_ms(10);
    }
}

/// Runs `f` on the socket set (for servers such as httpd).
pub fn with_sockets<R>(f: impl FnOnce(&mut SocketSet<'static>) -> R) -> Option<R> {
    with(|s| f(&mut s.sockets))
}

fn with<R>(f: impl FnOnce(&mut Stack) -> R) -> Option<R> {
    let mut g = NET.lock();
    g.as_mut().map(f)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetError {
    Down,
    DnsFailed,
    Timeout,
    Refused,
    Blocked,
    BadUrl,
    TooBig,
}

impl NetError {
    pub fn text(self) -> &'static str {
        match self {
            NetError::Down => "network is down",
            NetError::DnsFailed => "could not find that host name (DNS)",
            NetError::Timeout => "timed out",
            NetError::Refused => "connection refused",
            NetError::Blocked => "blocked by the Ferrum firewall",
            NetError::BadUrl => "bad address",
            NetError::TooBig => "page too big",
        }
    }
}

// ---- DNS ------------------------------------------------------------------------------

/// Host name (or dotted IP) -> IPv4 address.
pub fn resolve(name: &str) -> Result<[u8; 4], NetError> {
    if let Some(a) = security::parse_ip(name) {
        return Ok(a);
    }
    if !UP.load(Ordering::Relaxed) {
        return Err(NetError::Down);
    }
    let handle = with(|s| {
        let cx = s.iface.context();
        s.sockets.get_mut::<dns::Socket>(s.dns).start_query(cx, name, smoltcp::wire::DnsQueryType::A)
    })
    .ok_or(NetError::Down)?
    .map_err(|_| NetError::DnsFailed)?;
    let start = interrupts::ticks();
    loop {
        poll();
        let r = with(|s| s.sockets.get_mut::<dns::Socket>(s.dns).get_query_result(handle)).ok_or(NetError::Down)?;
        match r {
            Ok(addrs) => {
                for a in addrs.iter() {
                    #[allow(irrefutable_let_patterns)]
                    if let IpAddress::Ipv4(v4) = a {
                        return Ok(v4.octets());
                    }
                }
                return Err(NetError::DnsFailed);
            }
            Err(dns::GetQueryResultError::Pending) => {}
            Err(_) => return Err(NetError::DnsFailed),
        }
        if interrupts::ticks() - start > 6000 {
            with(|s| s.sockets.get_mut::<dns::Socket>(s.dns).cancel_query(handle));
            return Err(NetError::DnsFailed);
        }
        task::sleep_ms(5);
    }
}

// ---- TCP ------------------------------------------------------------------------------

static NEXT_PORT: AtomicU64 = AtomicU64::new(49152);

fn local_port() -> u16 {
    let p = NEXT_PORT.fetch_add(1, Ordering::Relaxed);
    (49152 + (p - 49152) % 16000) as u16
}

pub struct TcpConn {
    handle: SocketHandle,
}

impl TcpConn {
    pub fn connect(addr: [u8; 4], port: u16, timeout_ms: u64) -> Result<TcpConn, NetError> {
        if !security::firewall_would_allow(addr, port) {
            return Err(NetError::Blocked);
        }
        let handle = with(|s| {
            let sock = tcp::Socket::new(tcp::SocketBuffer::new(vec![0u8; 65535]), tcp::SocketBuffer::new(vec![0u8; 8192]));
            let h = s.sockets.add(sock);
            let cx = s.iface.context();
            let r = s.sockets.get_mut::<tcp::Socket>(h).connect(cx, (IpAddress::Ipv4(ip(addr)), port), local_port());
            (h, r)
        })
        .ok_or(NetError::Down)?;
        let conn = TcpConn { handle: handle.0 };
        if handle.1.is_err() {
            return Err(NetError::Refused);
        }
        let start = interrupts::ticks();
        loop {
            poll();
            let state = with(|s| s.sockets.get::<tcp::Socket>(conn.handle).state()).ok_or(NetError::Down)?;
            match state {
                tcp::State::Established => return Ok(conn),
                tcp::State::Closed | tcp::State::TimeWait => return Err(NetError::Refused),
                _ => {}
            }
            if interrupts::ticks() - start > timeout_ms {
                return Err(NetError::Timeout);
            }
            task::sleep_ms(2);
        }
    }

    pub fn send_all(&self, mut data: &[u8]) -> Result<(), NetError> {
        let start = interrupts::ticks();
        while !data.is_empty() {
            let n = with(|s| {
                let sock = s.sockets.get_mut::<tcp::Socket>(self.handle);
                if sock.can_send() {
                    sock.send_slice(data).unwrap_or(0)
                } else {
                    0
                }
            })
            .ok_or(NetError::Down)?;
            data = &data[n..];
            poll();
            if interrupts::ticks() - start > 10_000 {
                return Err(NetError::Timeout);
            }
            if n == 0 {
                task::sleep_ms(2);
            }
        }
        Ok(())
    }

    /// Reads until the server closes the connection.
    pub fn read_to_end(&self, max: usize, timeout_ms: u64, progress: &dyn Fn(usize)) -> Result<Vec<u8>, NetError> {
        let mut out = Vec::new();
        let mut buf = vec![0u8; 8192];
        let mut last = interrupts::ticks();
        loop {
            poll();
            let (n, open) = with(|s| {
                let sock = s.sockets.get_mut::<tcp::Socket>(self.handle);
                let n = if sock.can_recv() { sock.recv_slice(&mut buf).unwrap_or(0) } else { 0 };
                (n, sock.may_recv() || sock.can_recv())
            })
            .ok_or(NetError::Down)?;
            if n > 0 {
                out.extend_from_slice(&buf[..n]);
                last = interrupts::ticks();
                progress(out.len());
                if out.len() > max {
                    return Err(NetError::TooBig);
                }
                continue;
            }
            if !open {
                return Ok(out);
            }
            if interrupts::ticks() - last > timeout_ms {
                return if out.is_empty() { Err(NetError::Timeout) } else { Ok(out) };
            }
            task::sleep_ms(3);
        }
    }
}

impl Drop for TcpConn {
    fn drop(&mut self) {
        with(|s| {
            s.sockets.get_mut::<tcp::Socket>(self.handle).abort();
        });
        poll();
        with(|s| {
            s.sockets.remove(self.handle);
        });
    }
}

/// TCP connect scan: which of `ports` accept connections on `addr`.
pub fn port_scan(addr: [u8; 4], ports: &[u16], on_result: &mut dyn FnMut(u16, bool)) {
    for &p in ports {
        let open = TcpConn::connect(addr, p, 700).is_ok();
        on_result(p, open);
    }
}

// ---- ICMP ping ----------------------------------------------------------------------

/// Sends one echo request; returns the round-trip time in ms.
pub fn ping(addr: [u8; 4], seq: u16, timeout_ms: u64) -> Result<u64, NetError> {
    if !security::firewall_would_allow(addr, 0) {
        return Err(NetError::Blocked);
    }
    let ident = 0x4645; // "FE"
    let handle = with(|s| {
        let rx = icmp::PacketBuffer::new(vec![icmp::PacketMetadata::EMPTY; 4], vec![0u8; 1024]);
        let tx = icmp::PacketBuffer::new(vec![icmp::PacketMetadata::EMPTY; 4], vec![0u8; 1024]);
        let mut sock = icmp::Socket::new(rx, tx);
        let _ = sock.bind(icmp::Endpoint::Ident(ident));
        s.sockets.add(sock)
    })
    .ok_or(NetError::Down)?;
    let payload = b"Ferrum OS ping - forged in Rust!";
    let start = interrupts::ticks();
    let result = (|| {
        let sent = with(|s| {
            let caps = s.nic.capabilities();
            let sock = s.sockets.get_mut::<icmp::Socket>(handle);
            let repr = Icmpv4Repr::EchoRequest { ident, seq_no: seq, data: payload };
            match sock.send(repr.buffer_len(), IpAddress::Ipv4(ip(addr))) {
                Ok(buf) => {
                    let mut pkt = Icmpv4Packet::new_unchecked(buf);
                    repr.emit(&mut pkt, &caps.checksum);
                    true
                }
                Err(_) => false,
            }
        })
        .ok_or(NetError::Down)?;
        if !sent {
            return Err(NetError::Down);
        }
        loop {
            poll();
            let got = with(|s| {
                let sock = s.sockets.get_mut::<icmp::Socket>(handle);
                let mut b = [0u8; 256];
                if sock.can_recv() {
                    if let Ok((n, _)) = sock.recv_slice(&mut b) {
                        let pkt = Icmpv4Packet::new_unchecked(&b[..n]);
                        return pkt.msg_type() == smoltcp::wire::Icmpv4Message::EchoReply && pkt.echo_seq_no() == seq;
                    }
                }
                false
            })
            .ok_or(NetError::Down)?;
            if got {
                return Ok(interrupts::ticks() - start);
            }
            if interrupts::ticks() - start > timeout_ms {
                return Err(NetError::Timeout);
            }
            task::sleep_ms(1);
        }
    })();
    with(|s| {
        s.sockets.remove(handle);
    });
    result
}

// ======================================================================================
// URLs and HTTP
// ======================================================================================

#[derive(Clone, Debug)]
pub struct Url {
    pub https: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl Url {
    pub fn parse(s: &str) -> Option<Url> {
        let s = s.trim();
        let (https, rest) = if let Some(r) = s.strip_prefix("https://") {
            (true, r)
        } else if let Some(r) = s.strip_prefix("http://") {
            (false, r)
        } else {
            (false, s)
        };
        let (hostport, path) = match rest.find(['/', '?', '#']) {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let path = path.split('#').next().unwrap_or("/");
        let path = if path.starts_with('?') { alloc::format!("/{path}") } else { String::from(path) };
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().ok()?),
            None => (hostport, if https { 443 } else { 80 }),
        };
        if host.is_empty() || host.contains(' ') {
            return None;
        }
        Some(Url { https, host: host.to_ascii_lowercase(), port, path: if path.is_empty() { String::from("/") } else { path } })
    }

    pub fn to_string(&self) -> String {
        let default = if self.https { 443 } else { 80 };
        let port = if self.port == default { String::new() } else { alloc::format!(":{}", self.port) };
        alloc::format!("{}://{}{}{}", if self.https { "https" } else { "http" }, self.host, port, self.path)
    }

    /// Resolves a link found on this page (absolute, //host, /path or relative).
    pub fn join(&self, href: &str) -> Option<Url> {
        let href = href.trim();
        if href.starts_with("http://") || href.starts_with("https://") {
            return Url::parse(href);
        }
        if let Some(r) = href.strip_prefix("//") {
            return Url::parse(&alloc::format!("{}://{r}", if self.https { "https" } else { "http" }));
        }
        if href.contains(':') && !href.starts_with('/') && !href.starts_with('?') {
            return None; // mailto:, javascript:, ...
        }
        let mut u = self.clone();
        if href.starts_with('/') {
            u.path = String::from(href);
        } else if href.starts_with('?') {
            let base = self.path.split('?').next().unwrap_or("/");
            u.path = alloc::format!("{base}{href}");
        } else if href.starts_with('#') || href.is_empty() {
            return Some(u);
        } else {
            let base = self.path.split('?').next().unwrap_or("/");
            let dir = &base[..base.rfind('/').map(|i| i + 1).unwrap_or(0)];
            let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
            for seg in href.split('#').next().unwrap_or("").split('/') {
                match seg {
                    "." => {}
                    ".." => {
                        parts.pop();
                    }
                    s => parts.push(s),
                }
            }
            u.path = alloc::format!("/{}", parts.join("/"));
        }
        Some(u)
    }
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&alloc::format!("%{b:02X}")),
        }
    }
    out
}

pub struct Response {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    /// the address the page finally came from (after redirects)
    pub url: Url,
    /// how it was fetched: "direct", "gateway" or "frogfind"
    pub via: &'static str,
}

/// The helper on the Windows side (gateway.ps1) that fetches HTTPS pages.
pub const GATEWAY_PORT: u16 = 8090;

fn http_once(target_ip: [u8; 4], port: u16, host_header: &str, path: &str, progress: &dyn Fn(usize)) -> Result<(u16, Vec<(String, String)>, Vec<u8>), NetError> {
    let conn = TcpConn::connect(target_ip, port, 6000)?;
    // web pages on the host cannot add this header, so they cannot use the camera
    let own = if target_ip == GATEWAY && port == GATEWAY_PORT { "X-Ferrum: 1\r\n" } else { "" };
    let req = alloc::format!(
        "GET {path} HTTP/1.0\r\nHost: {host_header}\r\n{own}User-Agent: Mozilla/5.0 (Ferrum OS; x86_64) FerrumBrowser/2.0\r\nAccept: text/html,text/plain,*/*\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n"
    );
    conn.send_all(req.as_bytes())?;
    let raw = conn.read_to_end(4 << 20, 30_000, progress)?; // the gateway may take a while on big sites
    drop(conn);
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or(NetError::Timeout)?;
    let head = core::str::from_utf8(&raw[..split]).unwrap_or("");
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).unwrap_or(0);
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), String::from(v.trim())))
        .collect();
    let mut body = raw[split + 4..].to_vec();
    if headers.iter().any(|(k, v)| k == "transfer-encoding" && v.contains("chunked")) {
        body = dechunk(&body);
    }
    Ok((status, headers, body))
}

fn dechunk(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let Some(eol) = data[i..].windows(2).position(|w| w == b"\r\n") else { break };
        let size_str = core::str::from_utf8(&data[i..i + eol]).unwrap_or("0");
        let size = usize::from_str_radix(size_str.split(';').next().unwrap_or("0").trim(), 16).unwrap_or(0);
        i += eol + 2;
        if size == 0 || i + size > data.len() {
            break;
        }
        out.extend_from_slice(&data[i..i + size]);
        i += size + 2;
    }
    out
}

/// GET `path` from the gateway helper on the host (e.g. "/ai?q=...").
pub fn gateway_get(path: &str) -> Result<(u16, Vec<u8>), NetError> {
    let (status, _, body) = http_once(GATEWAY, GATEWAY_PORT, "localhost:8090", path, &|_| {})?;
    Ok((status, body))
}

pub fn gateway_alive() -> bool {
    TcpConn::connect(GATEWAY, GATEWAY_PORT, 800).is_ok()
}

/// FrogFind's "You're about to visit ... Continue >" page: returns the path of
/// the Continue link so the browser can follow it without a click.
fn frogfind_continue(body: &[u8]) -> Option<String> {
    let text = core::str::from_utf8(body).ok()?;
    if !text.contains("about to visit") {
        return None;
    }
    let at = text.find("Continue")?;
    let href = text[..at].rfind("href=\"")? + 6;
    let end = href + text[href..].find('"')?;
    let link = text[href..end].replace("&amp;", "&");
    let link = link.trim_start_matches("http://frogfind.com");
    Some(if link.starts_with('/') { String::from(link) } else { alloc::format!("/{link}") })
}

/// Downloads a page. Plain http goes straight to the server. https needs
/// encryption (TLS), so it is fetched by the gateway helper on the host,
/// or, if that is not running, by the free FrogFind proxy.
pub fn http_get(url: &Url, progress: &dyn Fn(usize)) -> Result<Response, NetError> {
    if !UP.load(Ordering::Relaxed) {
        return Err(NetError::Down);
    }
    let mut cur = url.clone();
    for _ in 0..6 {
        let (status, headers, body, via) = if cur.https {
            let target = cur.to_string();
            let path = alloc::format!("/fetch?url={}", url_encode(&target));
            match http_once(GATEWAY, GATEWAY_PORT, "localhost:8090", &path, progress) {
                Ok((s, h, b)) => (s, h, b, "gateway"),
                Err(_) => {
                    let ip = resolve("frogfind.com")?;
                    let path = alloc::format!("/read.php?a={}", url_encode(&target));
                    let (mut s, mut h, mut b) = http_once(ip, 80, "frogfind.com", &path, progress)?;
                    // FrogFind asks for one extra click on links from outside: take it
                    if let Some(next) = frogfind_continue(&b) {
                        let r = http_once(ip, 80, "frogfind.com", &next, progress)?;
                        (s, h, b) = r;
                    }
                    (s, h, b, "frogfind")
                }
            }
        } else {
            let ip = resolve(&cur.host)?;
            let host = if cur.port == 80 { cur.host.clone() } else { alloc::format!("{}:{}", cur.host, cur.port) };
            let (s, h, b) = http_once(ip, cur.port, &host, &cur.path, progress)?;
            (s, h, b, "direct")
        };
        let header = |name: &str| headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        if (300..400).contains(&status) {
            if let Some(loc) = header("location") {
                if let Some(next) = cur.join(&loc) {
                    cur = next;
                    continue;
                }
            }
        }
        // the gateway tells us the final address after its own redirects
        if let Some(f) = header("x-final-url").and_then(|u| Url::parse(&u)) {
            cur = f;
        }
        return Ok(Response {
            status,
            content_type: header("content-type").unwrap_or_else(|| String::from("text/html")),
            body,
            url: cur,
            via,
        });
    }
    Err(NetError::Timeout)
}
