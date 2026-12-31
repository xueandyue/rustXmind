//! Finder delivers open-document events to the running process, not argv.
//! Leave winit's application delegate intact. All callbacks run on the main thread.
use objc2::{define_class, msg_send, rc::Retained, sel, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSApplicationWillFinishLaunchingNotification};
use objc2_foundation::{
    MainThreadMarker, NSAppleEventDescriptor, NSAppleEventManager, NSNotification,
    NSNotificationCenter, NSObject,
};
use std::{cell::RefCell, collections::VecDeque, path::PathBuf};

thread_local! {
    static FILES:RefCell<VecDeque<PathBuf>>=const{RefCell::new(VecDeque::new())};
}
pub fn next_file() -> Option<PathBuf> {
    FILES.with(|q| q.borrow_mut().pop_front())
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements. AppKit owns the event loop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    pub struct RustXmindLaunchObserver;

    impl RustXmindLaunchObserver {
        #[unsafe(method(willLaunch:))]
        fn will_launch(&self,_note:&NSNotification){
            let manager=NSAppleEventManager::sharedAppleEventManager();
            // SAFETY: the selector below accepts the event and reply descriptors.
            // kCoreEventClass and kAEOpenDocuments are four-byte OSType values.
            unsafe {
                let _:()=msg_send![&*manager,setEventHandler:self,
                    andSelector:sel!(openDocuments:reply:),
                    forEventClass:u32::from_be_bytes(*b"aevt"),
                    andEventID:u32::from_be_bytes(*b"odoc")];
            }
        }

        #[unsafe(method(openDocuments:reply:))]
        fn open_documents(&self,event:&NSAppleEventDescriptor,_reply:Option<&NSAppleEventDescriptor>){
            // SAFETY: keyDirectObject is an AEKeyword (UInt32); the returned
            // descriptor is nullable and retained for this callback.
            let list:Option<Retained<NSAppleEventDescriptor>>=unsafe{
                msg_send![event,paramDescriptorForKeyword:u32::from_be_bytes(*b"----")]
            };
            let Some(list)=list else{return;};
            for index in 1..=list.numberOfItems(){
                let Some(url)=list.descriptorAtIndex(index).and_then(|v|v.fileURLValue()) else{continue;};
                if url.isFileURL(){
                    if let Some(path)=url.path(){
                        FILES.with(|q|q.borrow_mut().push_back(PathBuf::from(path.to_string())));
                    }
                }
            }
        }
    }
);

pub fn observe_launch() -> Retained<RustXmindLaunchObserver> {
    let mtm = MainThreadMarker::new().expect("AppKit must run on the main thread");
    let this = RustXmindLaunchObserver::alloc(mtm).set_ivars(());
    // SAFETY: NSObject.init returns an initialized instance. The caller retains the
    // observer until run_native returns. willLaunch: accepts one NSNotification.
    unsafe {
        let obs: Retained<RustXmindLaunchObserver> = msg_send![super(this), init];
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &obs,
            sel!(willLaunch:),
            Some(NSApplicationWillFinishLaunchingNotification),
            None,
        );
        obs
    }
}

pub fn route_quit_to_window() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(menu) = NSApplication::sharedApplication(mtm)
        .mainMenu()
        .and_then(|m| m.itemAtIndex(0))
        .and_then(|item| item.submenu())
    else {
        return;
    };
    for i in 0..menu.numberOfItems() {
        let Some(item) = menu.itemAtIndex(i) else {
            continue;
        };
        if item.action() == Some(sel!(terminate:)) {
            // SAFETY: nil targets the responder chain. NSWindow.performClose:
            // takes the menu item as sender and triggers our CloseRequested guard.
            unsafe {
                item.setTarget(None);
                item.setAction(Some(sel!(performClose:)));
            }
        }
    }
}
