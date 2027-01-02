//! macOS hands files and links to a running app through `application:openURLs:`, not argv.
//! winit registers no app delegate, so register one here.

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSApplicationDelegate};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSURL};

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RcbAppDelegate"]
    #[ivars = Box<dyn Fn(String)>]
    pub struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _app: &NSApplication, urls: &NSArray<NSURL>) {
            for url in urls.to_vec() {
                let arg = if url.isFileURL() { url.path() } else { url.absoluteString() };
                if let Some(arg) = arg {
                    (self.ivars())(arg.to_string());
                }
            }
        }
    }
);

/// Call after `EventLoop::new`; keep the result alive (AppKit holds its delegate weakly).
pub fn install(open: impl Fn(String) + 'static) -> Option<Retained<AppDelegate>> {
    let mtm = MainThreadMarker::new()?;
    let this = AppDelegate::alloc(mtm).set_ivars(Box::new(open) as Box<dyn Fn(String)>);
    let delegate: Retained<AppDelegate> = unsafe { msg_send![super(this), init] };
    NSApplication::sharedApplication(mtm).setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    Some(delegate)
}
