/** Put text on the clipboard and say whether it got there. The Clipboard API
 * can be missing or refused (no permission, the page not focused); the old
 * `execCommand('copy')` on a hidden field is tried before giving up, so a
 * Copy button can tell its user to select the text instead of claiming it
 * copied. */
export async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text)
      return true
    }
  } catch {
    // Fall through to the older way.
  }
  try {
    const field = document.createElement('textarea')
    field.value = text
    field.setAttribute('readonly', '')
    field.style.position = 'fixed'
    field.style.opacity = '0'
    document.body.appendChild(field)
    field.select()
    const copied = document.execCommand('copy')
    document.body.removeChild(field)
    return copied
  } catch {
    return false
  }
}
