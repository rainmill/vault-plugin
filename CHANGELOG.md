# Changelog

Notable changes to `rainmill-vault`. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/) as Cargo reads it: before 1.0 a minor
bump is breaking and a patch is additive.

## [Unreleased]

### Breaking

- Requires Laterite 0.13: the plugin declares itself in `plugin.yaml` and lists its versions in `updates/version.yaml`.

### Added

- Health per credential and slot: every use is noted, a check every five minutes judges it working, degraded, down or silent, and a change is announced as `health::Stopped`, `Degraded` or `Recovered`.
- The Credentials screen says beside a credential when it has stopped working, gone quiet or is failing now and then for a use, with the reason and since when.
- `SlotReg::expect_every` says how often a slot is used, so a credential that goes quiet is noticed; `Lease::empty` reports an answer with nothing of use.

### Added

- First cut. A credential vault for Laterite: kinds and slots other modules declare, labelled credentials sealed at rest, pools a slot cycles through, an allowance a period, and a count of what each credential spent.
- Usage page for each slot: charts by meter, by credential and of calls against errors over a chosen period, with a price a unit, an estimated cost and a projection for the month.
- `KindReg::category` files a kind under a `Category`; with several kinds the Credentials screen offers them from one New credential menu, grouped by category.
- `ActionReg` adds a button to the page of every credential of a kind; its `Action` answers with a message or a `Report` of results, which may offer further actions. A report's rows can be tried one by one (`Action::parts`), each filling in as it comes back.
- `ScopeReg` lets a credential belong to a record of another module (an app, say): the Credentials screen filters by it, and `lease_for` hands a record its own credential ahead of the global one. A kind's field can no longer be named `scope`.
- `SlotReg::unit` and `SlotReg::meter`, and `Lease::used_as(meter, units)` to count a use under a meter.
