// Vị trí phím vật lý (KeyboardEvent.code) sang mã quét của RDP. Phím mở rộng mang tiền tố 0xE0.
const m: Record<string, number> = {
  Escape: 1, Minus: 12, Equal: 13, Backspace: 14, Tab: 15, BracketLeft: 26, BracketRight: 27, Enter: 28, ControlLeft: 29, Semicolon: 39, Quote: 40, Backquote: 41,
  ShiftLeft: 42, Backslash: 43, Comma: 51, Period: 52, Slash: 53, ShiftRight: 54, NumpadMultiply: 55, AltLeft: 56, Space: 57, CapsLock: 58, NumLock: 69, ScrollLock: 70,
  Numpad7: 71, Numpad8: 72, Numpad9: 73, NumpadSubtract: 74, Numpad4: 75, Numpad5: 76, Numpad6: 77, NumpadAdd: 78, Numpad1: 79, Numpad2: 80, Numpad3: 81, Numpad0: 82, NumpadDecimal: 83,
  IntlBackslash: 86, F11: 87, F12: 88,
  NumpadEnter: 0xe01c, ControlRight: 0xe01d, NumpadDivide: 0xe035, PrintScreen: 0xe037, AltRight: 0xe038, Home: 0xe047, ArrowUp: 0xe048, PageUp: 0xe049, ArrowLeft: 0xe04b, ArrowRight: 0xe04d,
  End: 0xe04f, ArrowDown: 0xe050, PageDown: 0xe051, Insert: 0xe052, Delete: 0xe053, MetaLeft: 0xe05b, MetaRight: 0xe05c, ContextMenu: 0xe05d
};
[...'1234567890'].forEach((c, i) => m['Digit' + c] = 2 + i);
[...'QWERTYUIOP'].forEach((c, i) => m['Key' + c] = 16 + i);
[...'ASDFGHJKL'].forEach((c, i) => m['Key' + c] = 30 + i);
[...'ZXCVBNM'].forEach((c, i) => m['Key' + c] = 44 + i);
for (let i = 1; i <= 10; i++) m['F' + i] = 58 + i;
export const scancodes = m;
