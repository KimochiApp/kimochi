/**
 * Whether a pointer event is the reader's own: one from the browser, or the copy
 * host/linux-scan-input.js sends in place of one whose Shift state it corrected. That copy is the
 * only event a listener registered after it ever sees, so asking `isTrusted` alone would make a
 * listener work or not by the order the overlay happened to start in. The moves the overlay
 * makes up for the dictionary engines are neither.
 */
export function isRealPointer(event) {
  return event.isTrusted || event.kimochiStandsForReal === true
}
