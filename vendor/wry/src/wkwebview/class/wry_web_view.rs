// Copyright 2020-2024 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

use std::{collections::HashMap, sync::Mutex};

#[cfg(target_os = "macos")]
use objc2::runtime::ProtocolObject;
use objc2::{DeclaredClass, define_class, rc::Retained, runtime::Bool};
#[cfg(target_os = "macos")]
use objc2_app_kit::{NSDraggingDestination, NSEvent};
use objc2_foundation::{NSObjectProtocol, NSUUID};

#[cfg(target_os = "ios")]
use crate::wkwebview::ios::WKWebView::WKWebView;
#[cfg(target_os = "macos")]
use crate::{
  DragDropEvent,
  wkwebview::{drag_drop, synthetic_mouse_events},
};
#[cfg(target_os = "ios")]
use objc2_ui_kit::UIEvent as NSEvent;
#[cfg(target_os = "macos")]
use objc2_web_kit::WKWebView;

pub struct WryWebViewIvars {
  pub(crate) is_child: bool,
  #[cfg(target_os = "macos")]
  pub(crate) drag_drop_handler: Box<dyn Fn(DragDropEvent) -> bool>,
  #[cfg(target_os = "macos")]
  pub(crate) accept_first_mouse: objc2::runtime::Bool,
  /// rust-browser patch: extra right-click menu item (label, action).
  #[cfg(target_os = "macos")]
  pub(crate) context_menu_item: Option<(Box<dyn Fn() -> String>, Box<dyn Fn()>)>,
  /// rust-browser patch: intercept Cmd+key browser shortcuts on child WKWebViews.
  #[cfg(target_os = "macos")]
  pub(crate) key_equivalent_handler: Option<Box<dyn Fn(u16, bool) -> bool>>,
  #[cfg(target_os = "ios")]
  pub(crate) input_accessory_view_builder: Option<Box<crate::InputAccessoryViewBuilder>>,
  pub(crate) custom_protocol_task_ids: Mutex<HashMap<usize, Retained<NSUUID>>>,
}

define_class!(
  #[unsafe(super(WKWebView))]
  #[ivars = WryWebViewIvars]
  pub struct WryWebView;

  /// Overridden NSView methods.
  impl WryWebView {
    #[unsafe(method(performKeyEquivalent:))]
    fn perform_key_equivalent(&self, event: &NSEvent) -> Bool {
      #[cfg(target_os = "macos")]
      if let Some(handler) = &self.ivars().key_equivalent_handler {
        let flags = event.modifierFlags();
        let cmd = flags.contains(objc2_app_kit::NSEventModifierFlags::Command);
        let ctrl = flags.contains(objc2_app_kit::NSEventModifierFlags::Control);
        let alt = flags.contains(objc2_app_kit::NSEventModifierFlags::Option);
        if cmd && !ctrl && !alt {
          let shift = flags.contains(objc2_app_kit::NSEventModifierFlags::Shift);
          if handler(event.keyCode(), shift) {
            return Bool::YES;
          }
        } else if cmd && ctrl && !alt && event.keyCode() == 3 {
          // rust-browser patch: forward Cmd+Ctrl+F (fullscreen) using high bit 0x8000.
          let shift = flags.contains(objc2_app_kit::NSEventModifierFlags::Shift);
          if handler(0x8000 | event.keyCode(), shift) {
            return Bool::YES;
          }
        }
      }
      if self.ivars().is_child {
        Bool::NO
      } else {
        unsafe { objc2::msg_send![super(self), performKeyEquivalent: event] }
      }
    }

    #[cfg(target_os = "macos")]
    #[unsafe(method(acceptsFirstMouse:))]
    fn accept_first_mouse(&self, _event: &NSEvent) -> Bool {
      self.ivars().accept_first_mouse
    }

    /// rust-browser patch: append `context_menu_item` to WebKit's own right-click menu.
    #[cfg(target_os = "macos")]
    #[unsafe(method(willOpenMenu:withEvent:))]
    fn will_open_menu(&self, menu: &objc2_app_kit::NSMenu, event: &NSEvent) {
      unsafe {
        let _: () = objc2::msg_send![super(self), willOpenMenu: menu, withEvent: event];
      }
      if let Some((label, _)) = &self.ivars().context_menu_item {
        use objc2::MainThreadOnly;
        let mtm = objc2::MainThreadMarker::from(self);
        let title = objc2_foundation::NSString::from_str(&label());
        let item = unsafe {
          objc2_app_kit::NSMenuItem::initWithTitle_action_keyEquivalent(
            objc2_app_kit::NSMenuItem::alloc(mtm),
            &title,
            Some(objc2::sel!(rbContextMenuItem:)),
            objc2_foundation::ns_string!(""),
          )
        };
        unsafe { item.setTarget(Some(self)) };
        menu.addItem(&objc2_app_kit::NSMenuItem::separatorItem(mtm));
        menu.addItem(&item);
      }
    }

    #[cfg(target_os = "macos")]
    #[unsafe(method(rbContextMenuItem:))]
    fn rb_context_menu_item(&self, _sender: Option<&objc2::runtime::AnyObject>) {
      if let Some((_, on_select)) = &self.ivars().context_menu_item {
        on_select();
      }
    }

    #[cfg(target_os = "ios")]
    #[unsafe(method_id(inputAccessoryView))]
    fn input_accessory_view(&self) -> Option<Retained<objc2_ui_kit::UIView>> {
      if let Some(builder) = &self.ivars().input_accessory_view_builder {
        builder(self)
      } else {
        unsafe { objc2::msg_send![super(self), inputAccessoryView] }
      }
    }
  }
  unsafe impl NSObjectProtocol for WryWebView {}

  // Drag & Drop
  #[cfg(target_os = "macos")]
  unsafe impl NSDraggingDestination for WryWebView {
    #[unsafe(method(draggingEntered:))]
    fn dragging_entered(
      &self,
      drag_info: &ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>,
    ) -> objc2_app_kit::NSDragOperation {
      drag_drop::dragging_entered(self, drag_info)
    }

    #[unsafe(method(draggingUpdated:))]
    fn dragging_updated(
      &self,
      drag_info: &ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>,
    ) -> objc2_app_kit::NSDragOperation {
      drag_drop::dragging_updated(self, drag_info)
    }

    #[unsafe(method(performDragOperation:))]
    fn perform_drag_operation(
      &self,
      drag_info: &ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>,
    ) -> Bool {
      drag_drop::perform_drag_operation(self, drag_info)
    }

    #[unsafe(method(draggingExited:))]
    fn dragging_exited(&self, drag_info: &ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) {
      drag_drop::dragging_exited(self, drag_info)
    }
  }

  // Synthetic mouse events
  #[cfg(target_os = "macos")]
  impl WryWebView {
    #[unsafe(method(otherMouseDown:))]
    fn other_mouse_down(&self, event: &NSEvent) {
      synthetic_mouse_events::other_mouse_down(self, event)
    }

    #[unsafe(method(otherMouseUp:))]
    fn other_mouse_up(&self, event: &NSEvent) {
      synthetic_mouse_events::other_mouse_up(self, event)
    }
  }
);

// Custom Protocol Task Checker
impl WryWebView {
  pub(crate) fn add_custom_task_key(&self, task_id: usize) -> Retained<NSUUID> {
    let task_uuid = NSUUID::new();
    self
      .ivars()
      .custom_protocol_task_ids
      .lock()
      .unwrap()
      .insert(task_id, task_uuid.clone());
    task_uuid
  }
  pub(crate) fn remove_custom_task_key(&self, task_id: usize) {
    self
      .ivars()
      .custom_protocol_task_ids
      .lock()
      .unwrap()
      .remove(&task_id);
  }
  pub(crate) fn get_custom_task_uuid(&self, task_id: usize) -> Option<Retained<NSUUID>> {
    self
      .ivars()
      .custom_protocol_task_ids
      .lock()
      .unwrap()
      .get(&task_id)
      .cloned()
  }
}
