## The kinds of labels

| Kind | One document has | For |
|---|---|---|
| **Tag** | any number | subjects: "Car", "Tax 2026", "Warranty" |
| **Correspondent** | one | who it is from or to |
| **Document type** | one | bill, contract, statement |
| **Storage path** | one | [where the file is stored](File-Names-and-Folders#storage-paths) |
| **Custom field** | any number, each with a value | an amount, a date, a contract number, a link to another document |

You find them all under **Manage**. Deleting a label does not touch the documents that had it.

**Start small.** A handful of types and tags is easier to keep up than fifty, and the text search finds the rest.

## Rules

Each tag, correspondent, type and storage path can be given to new documents by itself. Edit it and choose under **Give it to new documents by**:

| Way | The label is given if the text of the document has… | Example |
|---|---|---|
| **None** | never | |
| **Any word** | at least one of these words | `invoice bill receipt` |
| **All words** | all of them, in any order | `power annual statement` |
| **Exact** | exactly this text | `City Power Company` |
| **Regular expression** | something this pattern fits | `Policy no\. \d{6}` |
| **Fuzzy** | about this text, 90 % the same. Good against reading mistakes. | `City Power Company` |
| **Auto** | see below | |

* Words are matched as whole words: `cat` does not fit "concatenate".
* In *Any word* and *All words*, quotes keep words together: `"city power" electricity`.
* A pattern has at most 256 characters.
* Rules apply to *new* documents. On older ones they show up as suggestions on the document's page, or [fill in many at once](#older-documents).

## Correspondents: found by themselves

A new correspondent needs no rule. It is set to **Auto**, and a new document gets it if

* its **name** is in the text. "City Power Ltd" is also found as "CITY POWER" or in `www.citypower.example`. Or
* the document has what **its other documents have in common**, such as an address or a customer number. This works from two documents on, also if you call it "Landlord" and that is written nowhere.

If nobody fits well enough, the document gets no correspondent. Make the correspondent once, and the next letter finds it.

* A name next to an IBAN does not count: that is only the bank the money goes to.
* A name that is in many letters of others, such as your own, stops counting once you have filed some of those.
* Names of one or two letters are not looked for. Two documents from that sender help, or a rule.
* If you do not want it for a correspondent, choose **None**. One with a rule is given by that rule only.

If the sender is not among your correspondents yet, the page of the document suggests the company it found in the text: **+ New correspondent**. One click makes it and chooses it.

## Auto: learning from your archive

Labels set to **Auto** are found by the words of a document, by pieces of them, and by who it is from, as learned from the documents that have the label already. It runs on your own computer, and learns within a minute or a few after you filed something.

* It needs examples: at least three documents with the label, and three without it. Only [correspondents](#correspondents-found-by-themselves) are also found by their name.
* It tries out on your own documents how sure it has to be. A label it cannot tell is not given at all.
* **If it is not sure of the type**, the page of the document suggests up to three, the most likely first. One click chooses it.
* Pieces of words help where a word is part of a longer one, as in "Stromrechnung", or was misread in a scan.
* It learns only from documents that left the [inbox](Inbox-and-Deadlines), so that it does not learn its own mistakes.
* **Rules count more than guesses.** If a rule names a type, the guess is not used.
* **System** (for administrators) says whether it has learned something yet.
* **How good is it with your documents?** `docker compose exec whitepaper whitepaper evaluate` learns from the older ones, files the newest as if they had just arrived, and says how many were right. It changes nothing.

What happens with labels that have **no rule**:

| Kind | Without a rule |
|---|---|
| Correspondent, document type | works like *Auto* |
| Tag, storage path | is suggested on the page of the document, and given only if you set it to *Auto* |

Choose **None** for a label that is never to be given or suggested.

## Older documents

Rules and *Auto* are for new documents. To catch up on those you have, select them in the list and choose **Fill in what is missing** (in the app: *Select documents → Actions*). They get a correspondent, type and storage path where they have none, and the tags that fit. What you chose stays as it is.

If the date of a document is a birthday, it is corrected as well: to the date in the text, or to the day the document was added if there is none. Leave out papers that really are from the day somebody was born.

Look through the result: whitepaper learns from it, too.

## Custom fields

Types: text, long text, whole number, number, amount of money, date, yes/no, selection, link, linked documents. The type cannot be changed later.

They can be searched, [filtered](Finding-Documents#filters) and set for many documents at once. A date field can feed the [deadlines](Inbox-and-Deadlines#deadlines) of the dashboard.
