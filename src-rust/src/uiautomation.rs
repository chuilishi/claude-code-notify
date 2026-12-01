//! Windows Terminal tab tracking through UI Automation.
//!
//! A tab is identified by its UIA RuntimeId, which stays stable while the tab
//! exists (also across reordering).

use windows::core::Result;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, SAFEARRAY};
use windows::Win32::System::Ole::{SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;

/// RuntimeId of the currently selected tab, or "" if it can't be determined.
pub fn get_selected_tab_runtime_id(hwnd: HWND) -> String {
    let find = || -> Result<String> {
        for tab in tab_items(hwnd)? {
            if selection_pattern(&tab).is_some_and(|p| unsafe { p.CurrentIsSelected() }.is_ok_and(|s| s.as_bool())) {
                return runtime_id(&tab);
            }
        }
        Ok(String::new())
    };
    find().unwrap_or_default()
}

/// Select the tab with `target` RuntimeId. Returns whether it was found.
pub fn select_tab_by_runtime_id(hwnd: HWND, target: &str) -> bool {
    let find = || -> Result<bool> {
        for tab in tab_items(hwnd)? {
            if runtime_id(&tab).as_deref() == Ok(target) {
                return Ok(selection_pattern(&tab).is_some_and(|p| unsafe { p.Select() }.is_ok()));
            }
        }
        Ok(false)
    };
    find().unwrap_or(false)
}

fn tab_items(hwnd: HWND) -> Result<Vec<IUIAutomationElement>> {
    unsafe {
        let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let root = automation.ElementFromHandle(hwnd)?;
        let is_tab = automation.CreatePropertyCondition(
            UIA_ControlTypePropertyId,
            &VARIANT::from(UIA_TabItemControlTypeId.0),
        )?;
        let found = root.FindAll(TreeScope_Descendants, &is_tab)?;
        (0..found.Length()?).map(|i| found.GetElement(i)).collect()
    }
}

fn selection_pattern(tab: &IUIAutomationElement) -> Option<IUIAutomationSelectionItemPattern> {
    unsafe { tab.GetCurrentPatternAs(UIA_SelectionItemPatternId).ok() }
}

/// Owns a SAFEARRAY returned by UIA and destroys it on every path.
struct SafeArray(*mut SAFEARRAY);

impl Drop for SafeArray {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = SafeArrayDestroy(self.0);
            }
        }
    }
}

/// RuntimeId as dotted integers, e.g. "42.1234.4.17".
fn runtime_id(element: &IUIAutomationElement) -> Result<String> {
    let sa = SafeArray(unsafe { element.GetRuntimeId()? });
    if sa.0.is_null() {
        return Ok(String::new());
    }
    let (lower, upper) = unsafe { (SafeArrayGetLBound(sa.0, 1)?, SafeArrayGetUBound(sa.0, 1)?) };
    let mut parts = Vec::new();
    for i in lower..=upper {
        let mut val: i32 = 0;
        unsafe { SafeArrayGetElement(sa.0, &i, &mut val as *mut i32 as *mut _)? };
        parts.push(val.to_string());
    }
    Ok(parts.join("."))
}
