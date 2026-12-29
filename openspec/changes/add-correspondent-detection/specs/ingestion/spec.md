# Spec Delta

## ADDED Requirements

### Requirement: Finding the correspondent
A new document SHALL get the correspondent it is from without a rule, by the name in its text or by the words its other documents have in common, if one fits clearly. This SHALL go for
correspondents set to `auto` and for those whose rule is empty, but not for those set to `none`. A rule that matches SHALL go first.

#### Scenario: Made a moment ago
- **WHEN** a user makes the correspondent "Huber Bau GmbH" and nothing else, and a letter that says "HUBER BAU" is taken in
- **THEN** the letter gets that correspondent

#### Scenario: Another name than in the letters
- **WHEN** two letters are filed under "Landlord", whose name is in neither, and a third one with the same address and account number is taken in
- **THEN** it gets the correspondent "Landlord"

#### Scenario: A stranger
- **WHEN** a letter comes from somebody who is no correspondent yet, about a subject others write about, too
- **THEN** it usually gets none

#### Scenario: The bank on a bill
- **WHEN** a bill names the bank with the IBAN to pay to, and that bank is a correspondent
- **THEN** the bill is not filed under the bank for that

#### Scenario: Not wanted
- **WHEN** a correspondent is set to `none`
- **THEN** no document gets it by itself
