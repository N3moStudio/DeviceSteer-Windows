//! Optional Windows DNS Client publisher for pairing. Registration and
//! withdrawal are asynchronous and may outlive the pairing worker.
use super::wide;
use mdns_sd::ServiceInfo;
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
};
use tokio::sync::oneshot;
use windows_sys::Win32::{
    Foundation::DNS_REQUEST_PENDING,
    NetworkManagement::Dns::{
        DNS_QUERY_REQUEST_VERSION1, DNS_SERVICE_INSTANCE, DNS_SERVICE_REGISTER_REQUEST,
        DnsServiceConstructInstance, DnsServiceDeRegister, DnsServiceFreeInstance,
        DnsServiceRegister,
    },
};

pub(crate) struct Publication(Arc<Request>);

struct Request {
    raw: DNS_SERVICE_REGISTER_REQUEST,
    ready: Mutex<Option<oneshot::Sender<Option<Publication>>>>,
}

// SAFETY: The request and its deep-copied DNS instance live at stable
// addresses. Only dnsapi accesses the instance after submission. Calls
// are sequenced by the completion callback. The sender is locked.
unsafe impl Send for Request {}
unsafe impl Sync for Request {}

impl Drop for Request {
    fn drop(&mut self) {
        // SAFETY: no pending call holds a reference at this point.
        unsafe { DnsServiceFreeInstance(self.raw.pServiceInstance) }
    }
}

impl Drop for Publication {
    fn drop(&mut self) {
        // DnsServiceDeRegister requires the same request and a null cancel handle.
        submit(&self.0, false);
    }
}

fn submit(request: &Arc<Request>, register: bool) -> bool {
    // One reference per pending call. Retain the caller's own reference
    // too, in case the callback runs before the function returns.
    let pending = Arc::into_raw(request.clone());
    // SAFETY: the request owns its pointers until the last callback.
    let status = unsafe {
        if register {
            DnsServiceRegister(&request.raw, null_mut())
        } else {
            DnsServiceDeRegister(&request.raw, null_mut())
        }
    };
    if status != DNS_REQUEST_PENDING as u32 {
        // SAFETY: synchronous rejection schedules no callback.
        unsafe { drop(Arc::from_raw(pending)) };
        return false;
    }
    true
}

unsafe extern "system" fn completed(
    status: u32,
    context: *const c_void,
    instance: *const DNS_SERVICE_INSTANCE,
) {
    // SAFETY: the callback receives the reference reserved by submit.
    let request = unsafe { Arc::from_raw(context.cast::<Request>()) };
    if !instance.is_null() && !std::ptr::eq(instance, request.raw.pServiceInstance) {
        // SAFETY: dnsapi transfers ownership of the result copy to us.
        unsafe { DnsServiceFreeInstance(instance) };
    }
    let tx = request
        .ready
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(tx) = tx {
        // If the user cancelled during registration, sending fails and
        // drops the publication here, withdrawing the late success.
        let _ = tx.send((status == 0).then(|| Publication(request)));
    }
}

// Publish the same instance, port and case-sensitive TXT records that
// the pairing worker already created. Reuse its random local host name
// and let Windows select the available addresses on the chosen interface.
fn construct(service: &ServiceInfo) -> *mut DNS_SERVICE_INSTANCE {
    let name = wide(service.get_fullname().trim_end_matches('.'));
    let host = wide(service.get_hostname().trim_end_matches('.'));
    let (keys, values): (Vec<_>, Vec<_>) = service
        .get_properties()
        .iter()
        .map(|p| (wide(p.key()), wide(p.val_str())))
        .unzip();
    let key_ptrs: Vec<_> = keys.iter().map(|k| k.as_ptr()).collect();
    let val_ptrs: Vec<_> = values.iter().map(|v| v.as_ptr()).collect();
    // SAFETY: names and TXT strings are NUL-terminated and the arrays
    // have equal lengths. The returned instance owns copies.
    unsafe {
        DnsServiceConstructInstance(
            name.as_ptr(),
            host.as_ptr(),
            null(),
            null(),
            service.get_port(),
            0,
            0,
            keys.len() as u32,
            key_ptrs.as_ptr(),
            val_ptrs.as_ptr(),
        )
    }
}

pub(crate) async fn start(service: &ServiceInfo, interface: u32) -> Option<Publication> {
    let instance = construct(service);
    if instance.is_null() {
        return None;
    }
    let (tx, rx) = oneshot::channel();
    let request = Arc::new_cyclic(|weak: &std::sync::Weak<Request>| Request {
        raw: DNS_SERVICE_REGISTER_REQUEST {
            Version: DNS_QUERY_REQUEST_VERSION1,
            InterfaceIndex: interface,
            pServiceInstance: instance,
            pRegisterCompletionCallback: Some(completed),
            pQueryContext: weak.as_ptr().cast_mut().cast(),
            ..Default::default()
        },
        ready: Mutex::new(Some(tx)),
    });
    if !submit(&request, true) {
        return None;
    }
    rx.await.ok().flatten()
}

// Use the Windows SDK implementation. Wine does not implement this constructor.
// This only builds and inspects a local structure. Nothing is published.
#[cfg(all(test, target_env = "msvc"))]
#[test]
fn windows_builds_the_expected_pairing_record_without_publishing_it() {
    let fields = [
        ("name", "DeviceSteer"),
        ("identifier", "sample-id"),
        ("authTag", "sample"),
    ];
    let service = ServiceInfo::new(
        idevice::remote_pairing::PAIRABLE_HOST_SERVICE_TYPE,
        "sample-id",
        "devicesteer-sample.local.",
        "",
        49270,
        &fields[..],
    )
    .unwrap();
    let instance = construct(&service);
    assert!(!instance.is_null());
    // SAFETY: this is our freshly constructed service instance.
    unsafe {
        let data = super::read_instance(&*instance);
        let name = super::from_wide((*instance).pszInstanceName);
        let host = super::from_wide((*instance).pszHostName);
        let port = (*instance).wPort;
        DnsServiceFreeInstance(instance);
        assert_eq!(port, 49270);
        assert_eq!(
            name.as_deref(),
            Some(service.get_fullname().trim_end_matches('.'))
        );
        assert_eq!(host.as_deref(), Some("devicesteer-sample.local"));
        for (k, v) in fields {
            assert_eq!(data.txt[k], v);
        }
    }
}
