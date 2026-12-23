# Proposal

## Why

Scanning opened the phone's camera app, one photo at a time: aim, press, confirm, and only then the app looked for the page. Whether it
had been found showed after the fact.

## What Changes

- The app gets a scanner of its own. It marks the edges of the page in the camera's picture and takes the photo by itself once it
  is at least 90 % sure and the page is held still. Several pages follow each other; a page is not taken twice.
- By hand at any time; taking photos automatically can be switched off; the phone's light can be switched on.
- Receipts: the scanner reads the QR code while it is pointed at it, without a photo.
- The app asks for the permission to use the camera when the scanner is opened first. It needs it because it now uses the camera
  itself. If the scanner cannot use the camera, it offers the camera app as before.

## Not taken over

- ML Kit's document scanner and CameraX: closed parts of Google's services, or megabytes of libraries and Gradle, for what
  the app can do already. Finding the page is the code that straightens photos, looking at small pictures.

## Capabilities

### Modified Capabilities
- `mobile/scanning`: capturing pages.

## Impact

- `mobile/core/src/live.rs` decides, `ScanActivity.java` shows and takes the photos. No new dependencies.
- New permission `CAMERA`, used only while the scanner is open.
