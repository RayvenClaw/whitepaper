### How is it different from paperless-ngx?

It is one program with SQLite instead of several services, and has an Android app of its own. It leaves out fetching mail, workflows, barcodes, nested tags and versions of documents.
If you need those, stay with paperless-ngx.

### Do my apps for paperless-ngx work?

Yes, with the new address. What differs is in [this list](https://github.com/RayvenClaw/whitepaper/blob/main/compat-exceptions.md).

### Am I locked in?

No. `whitepaper export` writes what paperless-ngx 3.6 can import, the original files are kept, and with a [template](File-Names-and-Folders) the folders make sense on their own.

### Is anything sent to the internet?

Not your documents: text recognition and automatic filing run on your computer. The app talks only to your server; for a receipt's QR code it may fetch the receipt from the shop.

### Which files can I add?

PDF, pictures and text. [The list](Adding-Documents#what-can-be-added).

### Does it change my original files?

Reading, cutting and cleaning do not. *Turn* and *Delete pages* do. [Details](Working-on-Pages#what-can-be-undone).

### Can I use Postgres or MariaDB?

No. SQLite is part of the program, and there is nothing to run beside it.

### Does it run on a Raspberry Pi?

There is no ready image. [Building one](Installation#arm-computers-such-as-a-raspberry-pi) is prepared but not tested.

### Is there an iOS app?

No. The web UI works in the phone's browser and can scan with its camera, and apps made for paperless-ngx work.

### Can my family use it, too?

Yes, with [accounts of their own](Users-and-Permissions).

### Is it free?

Yes, under the GPL, version 3. You may use, share and change it.

### Was AI used to write it?

Yes, for much of it. The [README](https://github.com/RayvenClaw/whitepaper#responsible-ai-disclosure) says what was reviewed by hand, and what that means.
