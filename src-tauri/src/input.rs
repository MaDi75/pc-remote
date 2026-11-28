// PC Remote — by MaDi75
// Copyright (c) 2026 MaDi75. All rights reserved.
//
// Ввод: печать текста, нажатие клавиш и сочетаний, движение и клики мыши (SendInput).

use std::mem::{size_of, zeroed};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_WHEEL, MOUSEINPUT, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F4, VK_HOME,
    VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};

fn key(vk: u16, scan: u16, flags: u32) -> INPUT {
    let mut i: INPUT = unsafe { zeroed() };
    i.r#type = INPUT_KEYBOARD;
    i.Anonymous.ki = KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    i
}

fn mouse(dx: i32, dy: i32, data: i32, flags: u32) -> INPUT {
    let mut i: INPUT = unsafe { zeroed() };
    i.r#type = INPUT_MOUSE;
    i.Anonymous.mi = MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    i
}

fn send(inputs: &[INPUT]) {
    if inputs.is_empty() {
        return;
    }
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
}

/// Напечатать произвольный текст (включая кириллицу и эмодзи) как Unicode-ввод.
pub fn type_text(text: &str) {
    for chunk in text.chars().collect::<Vec<_>>().chunks(64) {
        let mut inputs = Vec::with_capacity(chunk.len() * 4);
        for c in chunk {
            let mut buf = [0u16; 2];
            for u in c.encode_utf16(&mut buf) {
                inputs.push(key(0, *u, KEYEVENTF_UNICODE));
                inputs.push(key(0, *u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
            }
        }
        send(&inputs);
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
}

/// Нажать и отпустить одну клавишу.
fn tap(vk: u16) {
    send(&[key(vk, 0, 0), key(vk, 0, KEYEVENTF_KEYUP)]);
}

/// Сочетание: зажать модификаторы, нажать клавишу, отпустить всё.
fn combo(mods: &[u16], vk: u16) {
    let mut inputs: Vec<INPUT> = mods.iter().map(|m| key(*m, 0, 0)).collect();
    inputs.push(key(vk, 0, 0));
    inputs.push(key(vk, 0, KEYEVENTF_KEYUP));
    inputs.extend(mods.iter().rev().map(|m| key(*m, 0, KEYEVENTF_KEYUP)));
    send(&inputs);
}

/// Выполнить именованную клавишу/сочетание. Возвращает подпись для подсказки или None.
pub fn key_action(name: &str) -> Option<&'static str> {
    match name {
        "enter" => { tap(VK_RETURN); Some("⏎ Enter") }
        "esc" => { tap(VK_ESCAPE); Some("Esc") }
        "tab" => { tap(VK_TAB); Some("Tab") }
        "bsp" => { tap(VK_BACK); Some("⌫ Backspace") }
        "del" => { tap(VK_DELETE); Some("Delete") }
        "space" => { tap(VK_SPACE); Some("Пробел") }
        "up" => { tap(VK_UP); Some("↑") }
        "down" => { tap(VK_DOWN); Some("↓") }
        "left" => { tap(VK_LEFT); Some("←") }
        "right" => { tap(VK_RIGHT); Some("→") }
        "home" => { tap(VK_HOME); Some("Home") }
        "end" => { tap(VK_END); Some("End") }
        "pgup" => { tap(VK_PRIOR); Some("Page Up") }
        "pgdn" => { tap(VK_NEXT); Some("Page Down") }
        "altf4" => { combo(&[VK_MENU], VK_F4); Some("Alt+F4 — закрыть окно") }
        "win" => { tap(VK_LWIN); Some("⊞ Win — Пуск") }
        "desktop" => { combo(&[VK_LWIN], b'D' as u16); Some("⊞ Win+D — рабочий стол") }
        "copy" => { combo(&[VK_CONTROL], b'C' as u16); Some("Ctrl+C — копировать") }
        "paste" => { combo(&[VK_CONTROL], b'V' as u16); Some("Ctrl+V — вставить") }
        "cut" => { combo(&[VK_CONTROL], b'X' as u16); Some("Ctrl+X — вырезать") }
        "undo" => { combo(&[VK_CONTROL], b'Z' as u16); Some("Ctrl+Z — отменить") }
        "selall" => { combo(&[VK_CONTROL], b'A' as u16); Some("Ctrl+A — выделить всё") }
        "taskmgr" => { combo(&[VK_CONTROL, VK_SHIFT], VK_ESCAPE); Some("Диспетчер задач") }
        _ => None,
    }
}

const STEP: i32 = 40;

/// Действие мыши. Возвращает подсказку.
pub fn mouse_action(op: &str) -> Option<&'static str> {
    match op {
        "u" => { send(&[mouse(0, -STEP, 0, MOUSEEVENTF_MOVE)]); Some("Курсор ↑") }
        "d" => { send(&[mouse(0, STEP, 0, MOUSEEVENTF_MOVE)]); Some("Курсор ↓") }
        "l" => { send(&[mouse(-STEP, 0, 0, MOUSEEVENTF_MOVE)]); Some("Курсор ←") }
        "r" => { send(&[mouse(STEP, 0, 0, MOUSEEVENTF_MOVE)]); Some("Курсор →") }
        "cl" => { send(&[mouse(0, 0, 0, MOUSEEVENTF_LEFTDOWN), mouse(0, 0, 0, MOUSEEVENTF_LEFTUP)]); Some("Левый клик") }
        "rc" => { send(&[mouse(0, 0, 0, MOUSEEVENTF_RIGHTDOWN), mouse(0, 0, 0, MOUSEEVENTF_RIGHTUP)]); Some("Правый клик") }
        "dc" => {
            for _ in 0..2 {
                send(&[mouse(0, 0, 0, MOUSEEVENTF_LEFTDOWN), mouse(0, 0, 0, MOUSEEVENTF_LEFTUP)]);
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            Some("Двойной клик")
        }
        "su" => { send(&[mouse(0, 0, 120, MOUSEEVENTF_WHEEL)]); Some("Прокрутка ↑") }
        "sd" => { send(&[mouse(0, 0, -120, MOUSEEVENTF_WHEEL)]); Some("Прокрутка ↓") }
        _ => None,
    }
}
