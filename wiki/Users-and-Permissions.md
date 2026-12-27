Accounts are made under **Users & groups**.

## Two things decide what somebody can do

1. **Permissions of the account**: may this user add, change or delete documents, tags, and so on at all? They are given to the user, or to a group the user is in.
2. **Access to each document**: whose is it, and who else may see or change it?

A **superuser** may do everything and sees everything. Backups, the server's settings and imports are for superusers only.

## New users

| Preset | For |
|---|---|
| **Standard user** | manages own documents and labels |
| **Read only** | sees what is shared, changes nothing |
| **No permissions** | you choose them one by one |

For several people with the same rights make a group, and choose the members when you edit the users.

## Whose document is it?

| Added by | Owner |
|---|---|
| upload in the web UI, the app or the API | whoever sent it |
| the watched folder | nobody |

* **A document without an owner is open to everyone** with an account that may see documents.
* A document with an owner is seen by the owner, by superusers, and by those it was shared with.
* Under **Permissions** on the document's page the owner lets users and groups *view*, or *view and change* it. In the list this works for many documents at once.
* Only the owner or a superuser can change permissions.
* Labels and saved views can have an owner as well.

## A family, for example

* Everyone gets an account as *Standard user*.
* A group "Family" has all of them as members.
* What is for all is shared with "Family", or has the owner *Nobody*. What is private just stays with its owner.

## Forgotten password, lost phone

An administrator edits the user and sets a new password, or chooses **Reset 2FA**. If nobody can sign in any more, use the [command line](Command-Line#accounts). A password that is reset this way also ends the user's API tokens.
The last active superuser cannot be deleted or demoted.
