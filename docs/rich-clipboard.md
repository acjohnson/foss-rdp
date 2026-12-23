# Rich clipboard and image transfers

This document tracks the rich clipboard follow-up to plain-text sharing. See
[Clipboard sharing](clipboard.md) for behavior and current limits. The
implementation and validation are not yet complete across all platforms.

## Interoperability contract

- Keep `clipboard-text-v1` and its text messages unchanged. Advertise rich
  formats separately; an older client ignores the new advertisement. Neither
  endpoint sends new message variants until both explicitly negotiate them.
- Treat multiple representations of a clipboard selection as one item:
  `text/plain` plus `text/html` for formatted text, or `image/png` for a picture.
  Publish the representations together so the destination application can
  choose the best format. If rich negotiation or validation fails, retain a
  valid plain-text representation when one exists. Do not invent text for an
  image-only selection. Files, embedded objects, and RTF are out of scope.
- Keep transfer state scoped to the current connection and clipboard setting.
  Never export the initial contents on connect, re-enable, or reconnect;
  never log payloads; and do not re-export an item applied from the peer.
- Give metadata and payload independent bounds. For pictures, bound encoded
  bytes, dimensions, and total decoded pixels before allocating; reject
  malformed or animated PNG. Avoid sending pictures as JSON arrays of bytes
  or blocking video behind a full-size clipboard update. Test malformed data
  with the production validators, not just header parsing.
- Sanitize HTML with a parser and an allowlist before publishing it to the OS
  clipboard. Preserve inert formatting and safe links; remove active content,
  embedded objects, and references that can fetch resources on paste. Do not
  render inbound HTML in the viewer. Use a maintained PNG decoder rather than
  implementing one in the transport.

## First vertical slice: X11 and Win32

X11 offers the formats as targets on one `CLIPBOARD` selection, including
bounded incremental transfers for larger representations. Win32 publishes
Unicode text, the registered `HTML Format` with byte offsets, and a native
bitmap representation for consumers that do not request PNG. Transport PNG
is not a claim that destination apps accept a registered PNG format.

Test separate clipboard owners and consumers on both OS backends, then run a
real server and viewer session over TCP. In both directions, verify:

1. A rich consumer sees formatting (including a link and a list) and a plain
   consumer reads the same selection's text.
2. A picture consumer gets the expected dimensions, alpha, and pixel values.
3. Text-only peers still connect and paste; invalid rich data does not break
   video; opting out or reconnecting drops pending data and stale write acks.

Then extend the same contract to AppKit, Wayland data-control, the GNOME Shell
bridge, and Flutter. Flutter's plain-text clipboard API alone cannot preserve
multiple formats; use native clipboard integration where supported. Verify
mobile paste permissions and platform-specific format fallbacks independently.

## Apple clipboard verification

Linux CI tests the production iOS host's clipboard packet layout and length
bounds and compiles the release host against the iOS SDK. This does not run
UIKit or exercise paste permission prompts.

On a logged-in macOS test account with Xcode command-line tools, run:

```sh
bash scripts/apple/macos-clipboard-runtime.sh --disposable-clipboard
```

The AppKit probe replaces the desktop clipboard and uses separate processes to
copy and paste HTML with Unicode fallback and PNG in both directions, with the
production Objective-C bridge on one side. It checks PNG dimensions and byte
equality, not a packaged viewer or TCP session.

## Mobile native clipboard runtime probes

The Android emulator workflow runs a disposable app that embeds the viewer's
production Kotlin clipboard channel. It writes and reads native HTML with its
plain-text fallback and a PNG content URI, compares the PNG bytes, and decodes
the result to check dimensions, RGB, and alpha. The workflow also exercises cross-application paste and the native clipboard
channel connected to the production server over TCP.

The same Dart probe is available for a disposable iOS simulator on an Xcode
host. It uses the production UIKit clipboard method handler:

```sh
bash scripts/mobile/ios-clipboard-runtime.sh SIMULATOR_UDID
```

The project permits only Linux and Windows GitHub Actions hosts. Linux iOS
build checks cannot run this UIKit simulator probe or verify cross-app paste
prompts. Do not treat the static IPA audit as iOS runtime evidence.
