/**
 * The address a reset link set a password for, on its way from the reset page to the sign-in page (WEB-U-790): a browser
 * may fill in another account's. In this tab's own memory, never in the address line, where it would stay in the
 * history and in a proxy's log; taken away as soon as the sign-in page has it.
 */
const KEY = "tqa:reset-address";

export function leaveAddress(email: string) {
  try {
    window.sessionStorage.setItem(KEY, email);
  } catch {
    // Without the tab's memory the sign-in page starts empty, as it does for everyone.
  }
}

export function waitingAddress(): string | null {
  try {
    return window.sessionStorage.getItem(KEY);
  } catch {
    return null;
  }
}

export function forgetAddress() {
  try {
    window.sessionStorage.removeItem(KEY);
  } catch {
    // Nothing was kept there either.
  }
}
