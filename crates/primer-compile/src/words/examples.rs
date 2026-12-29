//! Whole-program examples referenced by the collected word table.

use crate::refusals::File;

use super::Program;

/// Bounded collection primitives, open-value `match`, and `..base` shape spread.
pub(super) const COLLECTIONS_AND_SPREAD: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
shape Profile
  name: string
  score: number

event client opened()

component App
  state scores: number[] = [1, 2, 3]
  state profile = Profile(name=\"Ada\", score=1)
  derive hit = find(scores, n => n > 1) ?? 0
  derive has_high = any(scores, n => n > 2)
  derive all_pos = all(scores, n => n > 0)
  derive high_count = count(scores, n => n >= 2)
  derive has_two = contains(scores, 2)
  derive without_two = remove(scores, 2)
  derive with_four = append(scores, 4)
  derive toggled = toggle(scores, 2)
  derive renamed = Profile(..profile, name=\"Grace\")
  derive tier = match high_count { case 0 => \"none\", case 1, 2 => \"few\", case _ => \"many\" }
  on opened
    done
  action done
    exit
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// Structural `type` aliases, exhaustive enum `match`, and `?.` / `??`.
pub(super) const TYPE_ALIASES_AND_COALESCE: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
type Status = enum<\"draft\", \"running\", \"paused\">

shape Detail
  note: option<string>

event client opened()

component App
  state status: Status = \"draft\"
  state detail: option<Detail> = none
  derive label =
    match status
      case \"draft\" => \"Draft\"
      case \"running\", \"paused\" => \"Active\"
  derive summary = detail?.note ?? label
  on opened
    done
  action done
    exit
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// Explicit `export`, `export use`, and `use ... as ...` aliases across files.
pub(super) const EXPORTS_AND_ALIASES: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use double as scale_two from \"helpers\"

event client opened()

component App
  derive value = scale_two(2)
  on opened
    done
  action done
    exit
",
        },
        File {
            path: "helpers.pr",
            text: "\
export use double from \"math\"
",
        },
        File {
            path: "math.pr",
            text: "\
export fn double(n: number): number = n * 2

fn internal_helper(n: number): number = n + 1
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A hosted web entry event (`event web`) paired with a `surface="web"` route.
pub(super) const WEB_SURFACE: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  landing \"/\"  surface=\"web\"
  welcome \"/welcome\"

event web landed(utm_source: option<string>)

component App
  on landed
    start

  action start(utm_source: option<string>)
    nav = push(nav, path(\"landing\"))

  action finish
    nav = replace(nav, path(\"welcome\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == \"landing\"
        Landing(continue_to_app=finish)
      if e.name == \"welcome\"
        Welcome(close=close)

component Landing
  props
    continue_to_app: action
  view
    column
      text \"Welcome to our web funnel\"
      button press=continue_to_app
        text \"Open App\"

component Welcome
  props
    close: action
  view
    column
      text \"Welcome back in the app\"
      button press=close
        text \"Done\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A component with `slot` placing passed `children` in its view via `has_slot()`.
pub(super) const SLOT_EXAMPLE: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path(\"home\"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Card
  slot
  view
    column padding=16
      if has_slot()
        children

component Home
  props
    close: action
  view
    column
      Card
        text \"Pro\"
        text \"Everything, billed yearly\"
      button press=close
        text \"Done\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A component use overriding a targeted element inside a single copy.
pub(super) const OVERRIDE_EXAMPLE: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    start
  action start
    nav = push(nav, path(\"home\"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)

component Card
  view
    column padding=16
      text \"Pro\" id=\"title\"

component Home
  props
    close: action
  view
    column
      Card border-radius=12
        override \"title\"
          text \"Annual\"
          color=#2563EB
      button press=close
        text \"Done\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A router: a page pushed, another pushed over it that an edge swipe
/// pops, a sheet over the first that a swipe closes, and its test.
pub(super) const SHOP: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use Detail from \"detail\"
use Plans from \"plans\"

routes nav
  detail \"/detail/:id\"
  plans \"/plans\"

event client opened()

component Shop
  on opened
    open

  action open
    if top(nav) == none
      nav = push(nav, path(\"detail\", \"a1\"))

  action upgrade
    nav = push(nav, path(\"plans\"))

  action next
    nav = push(nav, path(\"detail\", \"b2\"))

  action close
    if depth(nav) > 1
      nav = back(nav)
    else
      nav = empty(nav)
      exit

  view
    for e in stack(nav) key=e.id
      if e.name == \"detail\"
        Detail(which=e.params.id, upgrade=upgrade, next=next)
      if e.name == \"plans\"
        Plans(close=close)  presentation=\"sheet\" detent=\"medium large\" swipe=\"close\"
",
        },
        File {
            path: "detail.pr",
            text: "\
component Detail
  props
    which: string
    upgrade: action
    next: action

  view
    column
      text which id=\"which\"
      button id=\"upgrade\" press=upgrade
        text \"Upgrade\"
      button id=\"next\" press=next
        text \"Next\"
",
        },
        File {
            path: "plans.pr",
            text: "\
component Plans
  props
    close: action

  view
    column
      text \"Pick a plan.\"
      button id=\"close\" press=close
        text \"Not now\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"a swipe closes the plans\"
  event opened
  expect route detail
  expect text \"which\" == \"a1\"
  tap \"upgrade\"
  expect route plans
  swipe
  expect route detail
  expect has \"upgrade\"

test \"an edge swipe pops the next detail\"
  event opened
  tap \"next\"
  expect text \"which\" == \"b2\"
  swipe back
  expect text \"which\" == \"a1\"
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A route nested under another, opened with the one it is nested under
/// beneath it, and its test: `back` from it shows that one.
pub(super) const OPENED: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
routes nav
  plans \"/plans\"
    plan \"/plans/:id\"

event client opened()

component Shop
  on opened
    begin

  action begin
    nav = open(nav, path(\"plan\", \"pro\"))

  action pick
    nav = push(nav, path(\"plan\", \"basic\"))

  action close
    if depth(nav) > 1
      nav = back(nav)
    else
      exit

  view
    for e in stack(nav) key=e.id
      if e.name == \"plans\"
        Plans(pick=pick, close=close)
      if e.name == \"plan\"
        Plan(which=e.params.id, close=close)

component Plans
  props
    pick: action
    close: action

  view
    column
      text \"Plans\" id=\"title\"
      button id=\"pick\" press=pick
        text \"Basic\"
      button id=\"close\" press=close
        text \"Close\"

component Plan
  props
    which: string
    close: action

  view
    column
      text which id=\"which\"
      button id=\"close\" press=close
        text \"Back\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"a plan opens with the plans beneath it\"
  event opened
  expect route plan
  expect text \"which\" == \"pro\"
  tap \"close\"
  expect route plans
  expect text \"title\" == \"Plans\"
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A root that hears an opened link's address with `on navigate`, goes to
/// the location it matched, reads its query with `query`, and shows the
/// `notfound` row for an address that matches no route.
pub(super) const NAVIGATED: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use navigate from \"nux/app\"

routes nav
  plans \"/plans\"
  notfound \"/notfound\"

event client opened()

component Shop
  on opened
    begin

  on navigate
    follow

  action begin
    nav = push(nav, path(\"plans\"))

  action follow(to: Location)
    nav = go(nav, to)

  action close
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == \"plans\"
        Plans(code=query(e, \"code\"), close=close)
      if e.name == \"notfound\"
        Lost(close=close)

component Plans
  props
    code: string
    close: action

  view
    column
      text code id=\"code\"
      button id=\"close\" press=close
        text \"Close\"

component Lost
  props
    close: action

  view
    column
      text \"Not found\" id=\"title\"
      button id=\"close\" press=close
        text \"Close\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"an opened link shows its plans with the code it carries\"
  navigate \"/plans\" refused
  event opened
  navigate \"/plans?code=FRIEND\"
  expect route plans
  expect text \"code\" == \"FRIEND\"
  navigate \"/nowhere\"
  expect route notfound
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A router handed to a component, which pushes on it and hands the
/// result back to the root; the entry each row shows, handed on; and a
/// router kept in a component's state and stored back, whose page is a
/// new visit.
pub(super) const HANDED: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
routes nav
  home \"/home\"
  detail \"/detail/:id\"

event client opened()

component Shop
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action commit(value: Router)
    nav = value

  action close
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home(nav=nav, entry=e, commit=commit)
      if e.name == \"detail\"
        Detail(which=e.params.id, entry=e, close=close)  presentation=\"sheet\" swipe=\"close\"

component Home
  props
    nav: Router
    entry: Entry
    commit: action(Router)

  state saved = nav

  action keep
    saved = nav

  view
    column
      text `At ${entry.name}` id=\"at\"
      button id=\"open\" press=commit(push(nav, path(\"detail\", \"a1\")))
        text \"Open\"
      button id=\"keep\" press=keep
        text \"Keep\"
      button id=\"again\" press=commit(push(saved, path(\"detail\", \"b2\")))
        text \"Again\"

component Detail
  props
    which: string
    entry: Entry
    close: action

  view
    column
      text `Visit ${entry.id} of ${which}` id=\"visit\"
      button id=\"close\" press=close
        text \"Close\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"a page pushed on the router a component is handed\"
  event opened
  expect text \"at\" == \"At home\"
  tap \"open\"
  expect route detail
  expect text \"visit\" == \"Visit 2 of a1\"

test \"an old router stored back shows its page as a new visit\"
  event opened
  tap \"keep\"
  tap \"open\"
  expect text \"visit\" == \"Visit 2 of a1\"
  tap \"close\"
  tap \"again\"
  expect route detail
  expect text \"visit\" == \"Visit 3 of b2\"
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A send whose steps run on the server, a tap that sends it, and a test
/// of each kind.
pub(super) const CONNECTOR: Program = Program {
    files: &[
        File {
            path: "crm.pr",
            text: "\
shape Contact
  id: string

send create_contact(email: string, source: string): Contact  needs server
send post_message(channel: string, text: string)  needs server
",
        },
        File {
            path: "main.pr",
            text: "\
use create_contact, post_message, Contact from \"crm\"

event client offer_requested()

send book_call(email: string): Contact  needs server
  let contact = create_contact(email=email, source=\"coach_offer\")
  post_message(channel=\"#sales\", text=`New coach call: ${contact.id}`)
  contact

component Offer
  mutation booked: Contact

  on offer_requested
    book

  action book
    if not pending(booked)
      send booked = book_call(email=\"ana@example.com\")
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"the offer books a call\"
  event offer_requested
  book_call answers id=\"c_1\"
  expect state booked != none

test \"booking makes the contact, then tells sales\"
  call book_call email=\"ana@example.com\"
  create_contact answers id=\"c_1\"
  expect sent post_message channel=\"#sales\"
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// An event with two values, heard by an action that takes the first, at
/// most once a week.
pub(super) const HEARD: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use Welcome from \"welcome\"

routes nav
  welcome \"/\"

event client signed_up(plan: string, seats: number)

component Hello
  state chosen = \"\"

  on signed_up
    once(start, per=7d)

  action start(plan: string)
    chosen = plan
    nav = push(nav, path(\"welcome\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Welcome(close=close)  presentation=\"sheet\" swipe=\"close\"
",
        },
        File {
            path: "welcome.pr",
            text: "\
component Welcome
  props
    close: action

  view
    column
      text \"Ten quiet minutes, every day.\" id=\"title\"
      button id=\"close\" press=close
        text \"Begin\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"she signs up\"
  event signed_up plan=\"free\" seats=2
  expect route welcome
  tap \"close\"
  expect ended
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A component, what starts it, a tap, and its test.
pub(super) const HELLO: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use Welcome from \"welcome\"

routes nav
  welcome \"/\"

event client signed_up()

component Hello
  on signed_up
    start

  action start
    nav = push(nav, path(\"welcome\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Welcome(close=close)  presentation=\"sheet\" swipe=\"close\"
",
        },
        File {
            path: "welcome.pr",
            text: "\
component Welcome
  props
    close: action

  view
    column
      text \"Ten quiet minutes, every day.\" id=\"title\"
      button id=\"close\" press=close
        text \"Begin\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"a tap closes the welcome\"
  event signed_up
  expect route welcome
  expect text \"title\" == \"Ten quiet minutes, every day.\"
  expect has \"close\"
  tap \"close\"
  expect route none
  expect missing \"close\"
  expect ended
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A component with two named previews at the top of its file.
pub(super) const PREVIEW_EXAMPLE: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use PlanCard from \"plan-card\"

routes nav
  paywall \"/\"

event client opened()

component Show
  on opened
    open

  action open
    nav = push(nav, path(\"paywall\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      PlanCard(name=\"Yearly\", price=\"$59.99\", on=true, press=close)
",
        },
        File {
            path: "plan-card.pr",
            text: "\
component PlanCard
  props
    name: string
    price: string
    on: boolean
    press: action

  view
    button role=\"radio\" checked=on press=press
      text name
      text price

preview \"Checked\"
  PlanCard(name=\"Yearly\", price=\"$59.99\", on=true)

preview \"Unchecked\"
  PlanCard(name=\"Yearly\", price=\"$59.99\", on=false)
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A root file naming two people for Play at its top, one with `given` lines
/// and one empty scaffold.
pub(super) const PERSON_EXAMPLE: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
use access, customer from \"nuxie/person\"

routes nav
  home \"/\"

event client opened()

shape Customer
  plan: option<string>

component Show
  resource who: Customer = customer()
  resource pro = access(\"pro\")

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home(paid=pro)

component Home
  props
    paid: boolean

  view
    if paid
      text \"Pro\"
    else
      text \"Free\"

person \"Subscriber\"
  given pro = true
  given who.plan = \"pro\"

person \"New person\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A component, what starts it, a tap, and a take at the top of a `.pr`
/// file.
pub(super) const TAKE_EXAMPLE: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use Welcome from \"welcome\"

routes nav
  welcome \"/\"

event client signed_up()

take departure
  event signed_up
  expect route welcome
  tap \"close\"
  expect ended

component Hello
  on signed_up
    start

  action start
    nav = push(nav, path(\"welcome\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Welcome(close=close)  presentation=\"sheet\" swipe=\"close\"
",
        },
        File {
            path: "welcome.pr",
            text: "\
component Welcome
  props
    close: action

  view
    column
      text \"Ten quiet minutes, every day.\" id=\"title\"
      button id=\"close\" press=close
        text \"Begin\"
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A purchase, and what happens when it goes through, is declined or
/// fails.
pub(super) const PURCHASE: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use Product, Purchase, product, purchase from \"nux/store\"

routes nav
  paywall \"/\"
  done \"/done\"

event client upgrade_tapped()

component Upgrade
  resource yearly = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")

  mutation bought: Purchase  then after_purchase  else after_purchase_failed
  state declined = false

  on upgrade_tapped
    start

  action start
    nav = push(nav, path(\"paywall\"))

  action buy
    declined = false
    send bought = purchase(yearly)

  action after_purchase(result: Purchase)
    let status = result.status
    if status == \"completed\"
      nav = replace(nav, path(\"done\"))
    else if status == \"failed\"
      declined = true

  action after_purchase_failed
    declined = true

  action close
    exit

  action finish
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == \"paywall\"
        Paywall(product=yearly, waiting=pending(bought), failed=declined or failed(bought), buy=buy, close=close)  presentation=\"sheet\" swipe=\"close\"
      if e.name == \"done\"
        Done(close=finish)

component Paywall
  props
    product: Product
    waiting: boolean
    failed: boolean
    buy: action
    close: action

  view
    column
      text product.price id=\"price\"
      if waiting
        text \"Waiting for the store.\" id=\"waiting\"
      else
        button id=\"buy\" press=buy
          text \"Continue\"
      if failed
        text \"The purchase did not go through. Try again in a moment.\" id=\"error\"
      button id=\"close\" press=close
        text \"Not now\"

component Done
  props
    close: action

  view
    column
      text \"You are all set.\"
      button id=\"close\" press=close
        text \"Done\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"a purchase that goes through lands on done\"
  given yearly.price = \"$59.99\"
  event upgrade_tapped
  expect text \"price\" == \"$59.99\"
  tap \"buy\"
  purchase answers status=\"completed\"
  expect route done

test \"a purchase the store declines stays on the paywall\"
  given yearly.price = \"$59.99\"
  event upgrade_tapped
  tap \"buy\"
  purchase answers status=\"failed\"
  expect state declined == true
  expect state bought != none
  expect route paywall

test \"a purchase that gets no answer says so\"
  given yearly.price = \"$59.99\"
  event upgrade_tapped
  tap \"buy\"
  expect state pending(bought)
  purchase fails \"timeout\"
  expect state failed(bought)
  expect state not pending(bought)
  expect has \"error\"
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// Components pushed on one another, and the way back.
pub(super) const ONBOARDING: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
routes nav
  welcome \"/\"
  question \"/question\"
  plan \"/plan\"

event client signed_up()

component Onboarding
  on signed_up
    start

  action start
    nav = push(nav, path(\"welcome\"))

  action next
    nav = push(nav, path(\"question\"))

  action answer
    nav = replace(nav, path(\"plan\"))

  action step_back
    nav = back(nav)

  action start_over
    nav = go(nav, path(\"welcome\"))

  action finish
    nav = empty(nav)

  action close
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == \"welcome\"
        Welcome(next=next, close=close)  presentation=\"cover\"
      if e.name == \"question\"
        Question(answer=answer, previous=step_back)
      if e.name == \"plan\"
        Plan(previous=step_back, again=start_over, close=finish)

component Welcome
  props
    next: action
    close: action

  view
    column
      text \"Ten quiet minutes, every day.\"
      button id=\"next\" press=next
        text \"Get started\"
      button id=\"close\" press=close
        text \"Not now\"

component Question
  props
    answer: action
    previous: action

  view
    column
      text \"How long do you have each day?\"
      button id=\"answer\" press=answer
        text \"Ten minutes\"
      button id=\"back\" press=previous
        text \"Back\"

component Plan
  props
    previous: action
    again: action
    close: action

  view
    column
      text \"Ten minutes a day, starting tonight.\"
      button id=\"back\" press=previous
        text \"Back\"
      button id=\"again\" press=again
        text \"Start over\"
      button id=\"close\" press=close
        text \"Done\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"the question opens from the welcome, and back returns to it\"
  event signed_up
  tap \"next\"
  expect route question
  tap \"back\"
  expect route welcome

test \"an answer takes the question's place, so back skips it\"
  event signed_up
  tap \"next\"
  tap \"answer\"
  expect route plan
  tap \"back\"
  expect route welcome

test \"start over goes back to the welcome under the plan\"
  event signed_up
  tap \"next\"
  tap \"answer\"
  tap \"again\"
  expect route welcome
  tap \"next\"
  expect route question

test \"done on the plan closes every component\"
  event signed_up
  tap \"next\"
  tap \"answer\"
  tap \"close\"
  expect route none
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// Tasks for the evening, for a person who is away then.
pub(super) const EVENING: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use access from \"nuxie/person\"
use app from \"nux/app\"

routes nav
  offer \"/\"

event client trial_started()

component Reminder
  resource pro = access(\"pro\")
  state offer_due = false
  state ready = false

  on trial_started
    arm

  action arm
    offer_due = true

  task due  when offer_due and not pro
    after(next 18:00, mark_ready)

  task show  when ready  needs ui
    change(show_offer)

  task lapse  when ready and not app.open
    after(6h, give_up)

  action mark_ready
    offer_due = false
    ready = true

  action show_offer
    ready = false
    nav = push(nav, path(\"offer\"))

  action give_up
    ready = false
    exit

  action decline
    exit

  view
    for e in stack(nav) key=e.id
      Offer(close=decline)  presentation=\"sheet\" swipe=\"close\"

component Offer
  props
    close: action

  view
    column
      text \"A year for less, tonight only.\"
      button id=\"close\" press=close
        text \"No thanks\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"a person away at 18:00 sees the offer when they come back\"
  given pro = false
  clock to 09:00
  event trial_started
  app closes
  clock to 18:00
  expect route none
  expect held server
  clock to 20:00
  app opens
  expect route offer
  expect held client

test \"an offer nobody comes back for ends the Experience\"
  given pro = false
  clock to 09:00
  event trial_started
  app closes
  clock +2d
  app opens
  expect route none
  expect ended
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// An offer on two of the person's devices: closed on one, it is not shown on the other.
pub(super) const TWO_DEVICES: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use app_opened from \"nux/app\"

routes nav
  offer \"/\"

component Offer
  on app_opened
    once(show)

  action show
    nav = push(nav, path(\"offer\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Deal(close=close)  presentation=\"sheet\" swipe=\"close\"

component Deal
  props
    close: action

  view
    column
      text \"Half off this week.\" id=\"title\"
      button id=\"close\" press=close
        text \"Not now\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"closed on her phone, her iPad does not ask\"
  event app_opened
  tap \"close\"
  on ipad
  app opens
  event app_opened
  expect route none

test \"still open on her phone, it opens on her iPad too\"
  event app_opened
  on ipad
  app opens
  event app_opened
  expect route offer
  expect held client
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// Tasks for a person who has not come back, on how long ago they were
/// last seen.
pub(super) const NUDGE: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use last_seen from \"nuxie/person\"
use app from \"nux/app\"

routes nav
  greeting \"/\"

event client onboarding_completed()

component Nudge
  state finished = false
  state came_back = false

  on onboarding_completed
    finish

  action finish
    finished = true

  task gone  when finished and (match last_seen { case some(last_seen) => since(last_seen), case none => 0s }) >= 3d
    change(mark_back)

  task welcome  when came_back  needs ui
    change(greet)

  task lapse  when came_back and not app.open
    after(7d, stop)

  task stop_waiting  when finished
    after(30d, stop)

  action mark_back
    finished = false
    came_back = true

  action greet
    came_back = false
    nav = push(nav, path(\"greeting\"))

  action stop
    finished = false
    came_back = false
    exit

  action close
    exit

  view
    for e in stack(nav) key=e.id
      WelcomeBack(close=close)  presentation=\"sheet\" swipe=\"close\"

component WelcomeBack
  props
    close: action

  view
    column
      text \"Good to see you again.\"
      button id=\"close\" press=close
        text \"Carry on\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"someone who keeps coming back is not nudged\"
  event onboarding_completed
  clock +30d
  expect route none
  expect ended
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A root task that starts an Experience the first time she is in the
/// app, and never again.
pub(super) const GREETED: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
routes nav
  hello \"/\"

component Greeting
  state greeted = false

  task greet  needs ui
    change(once(begin))

  action begin
    greeted = true
    nav = push(nav, path(\"hello\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Hello(close=close)  presentation=\"sheet\" swipe=\"close\"

component Hello
  props
    close: action

  view
    column
      text \"Good to see you.\"
      button id=\"close\" press=close
        text \"Thanks\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"she is greeted the first time she is in the app, and never again\"
  expect route hello
  tap \"close\"
  expect ended
  app closes
  app opens
  expect ended
  expect route none
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// Three ways in, each with how often it starts, a task that decides on the
/// push's offer once the server has answered, and a task that ends the
/// Experience once she has bought.
pub(super) const WEEKLY: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use access from \"nuxie/person\"
use Purchase, product, purchase from \"nux/store\"
use app_opened from \"nux/app\"

event client offer_push_opened()
event client upgrade_tapped()

routes nav
  welcome \"/\"
  offer \"/offer\"

component Weekly
  resource pro = access(\"pro\")
  resource yearly = product(ios=\"app.pro.yearly\", android=\"pro:yearly\")

  state asked = false

  mutation bought: Purchase  refreshes pro

  on app_opened
    once(welcome_them)

  on offer_push_opened
    once(push_offer, per=7d)

  on upgrade_tapped
    show_offer

  task offer  when asked and not pending(pro)  needs ui
    change(decide)

  task paid  when pro
    change(stop)

  action welcome_them
    nav = push(nav, path(\"welcome\"))

  action push_offer
    asked = true

  action decide
    asked = false
    if not pro
      nav = push(nav, path(\"offer\"))

  action show_offer
    nav = push(nav, path(\"offer\"))

  action buy
    send bought = purchase(yearly)

  action stop
    exit

  action close
    exit

  view
    for e in stack(nav) key=e.id
      if e.name == \"welcome\"
        Welcome(close=close)  presentation=\"sheet\" swipe=\"close\"
      if e.name == \"offer\"
        Offer(buy=buy, close=close)  presentation=\"sheet\" swipe=\"close\"

component Welcome
  props
    close: action

  view
    column
      text \"Ten quiet minutes, every day.\"
      button id=\"close\" press=close
        text \"Begin\"

component Offer
  props
    buy: action
    close: action

  view
    column
      text \"A year of calm, at half the price.\"
      button id=\"buy\" press=buy
        text \"Take the offer\"
      button id=\"close\" press=close
        text \"Not now\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"the first open shows the welcome, one time\"
  given pro = false
  given yearly.id = \"app.pro.yearly\"
  event app_opened
  expect route welcome
  tap \"close\"
  expect ended
  event app_opened
  expect route none

test \"the push opens the offer again only after seven days\"
  given pro = false
  given yearly.id = \"app.pro.yearly\"
  event offer_push_opened
  expect route offer
  tap \"close\"
  clock +6d
  event offer_push_opened
  expect route none
  clock +1d
  event offer_push_opened
  expect route offer

test \"buying while the offer shows ends the Experience\"
  given pro = false
  given yearly.id = \"app.pro.yearly\"
  event offer_push_opened
  tap \"buy\"
  purchase answers status=\"completed\"
  access answers true
  expect ended
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// What a host answers and performs, declared and used.
pub(super) const HOST: Program = Program {
    files: &[
        File {
            path: "host.pr",
            text: "\
shape Profile
  first_name: option<string>

resource profile: Profile  needs server
resource beta: option<boolean>  needs server
source tier()  needs server

source labels(basic: string, plus: string): map(enum<\"basic\", \"plus\">, string)  needs client

shape Redeemed
  valid: boolean

shape Entered
  code: string

shape Code
  text: string

send redeem(code: string): Redeemed  needs server
send check(code: string): Redeemed  needs server
send noted(event: string, props?)  needs server
source available(code): Redeemed  needs server
source seats_left(code: string)  needs server
",
        },
        File {
            path: "main.pr",
            text: "\
use profile, beta, tier, labels, redeem, check, noted, available, seats_left, Redeemed, Entered, Code from \"host\"

event client code_entered()

component Codes
  mutation redeemed: Redeemed  queue  refreshes open_code  then judge
  mutation checked: Redeemed  parallel
  mutation previewed: Redeemed  latest
  state applied = false  persist
  state code = \"SPRING\"
  resource open_code = available(code=Code(text=code))  when code != \"\"  retry=backoff(3, base=500ms, max=5s)  transient
  derive code_open = current(open_code) and open_code.valid
  resource seats: number = seats_left(code=code)
  derive few_seats = seats < 3

  resource level: enum<\"basic\", \"plus\"> = tier()
  resource level_names = labels(basic=\"Basic\", plus=\"Plus\")
  derive level_text = level_names[level]
  derive first_name = match profile.first_name { case some(known) => known, case none => \"friend\" }
  derive in_beta = match beta { case some(beta) => beta, case none => false }
  derive no_connection = match failure(redeemed) { case some(fault) => fault.code == \"offline\", case none => false }

  on code_entered
    apply

  action apply
    noted(\"code_entered\", props=Entered(code=code))
    send redeemed = redeem(\"SPRING\")
    send checked = check(\"SPRING\")

  action judge
    match redeemed
      case some(redeemed)
        applied = redeemed.valid
      case none
    exit

  action again
    refresh open_code
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"a valid code is applied\"
  event code_entered
  redeem answers valid=true
  expect state applied == true
  expect saved applied == true
  expect sent noted event=\"code_entered\" props.code=\"SPRING\"
  expect not sent noted
  expect called redeem code=\"SPRING\"
  expect not called redeem
  expect ended

test \"with no connection the code is not applied\"
  offline
  event code_entered
  expect state failed(redeemed)
  expect state no_connection == true
  expect state applied == false
  online
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// The person's answer to "What is your goal?" written on her with
/// `update_customer`, or removed with `unset_customer`.
pub(super) const CUSTOMER_WRITE: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
use update_customer, unset_customer from \"nuxie/person\"

routes nav
  ask \"/\"

event client signed_up()

shape Profile
  goal: option<enum<\"calm\", \"sleep\">>

component Onboarding
  on signed_up
    begin

  action begin
    nav = push(nav, path(\"ask\"))

  action picked(goal: enum<\"calm\", \"sleep\">)
    update_customer(Profile(goal=some(goal)))
    exit

  action clear
    unset_customer([\"goal\"])
    exit

  view
    for e in stack(nav) key=e.id
      Ask(picked=picked, clear=clear)  presentation=\"sheet\" swipe=none

component Ask
  props
    picked: action(enum<\"calm\", \"sleep\">)
    clear: action

  view
    column
      text \"What is your goal?\"
      button id=\"calm\" press=picked(\"calm\")
        text \"Calm\"
      button id=\"sleep\" press=picked(\"sleep\")
        text \"Sleep\"
      button id=\"clear\" press=clear
        text \"Clear\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A form: rules after a shape's fields' types, an email field whose
/// problem shows beneath it, a Finish that `valid` greys out, the
/// answers handed to the server with `submit` once they pass, and the
/// latest answers read back with `response`.
pub(super) const INTAKE: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
use submit, response from \"nuxie/responses\"

routes nav
  form \"/\"

event client signed_up()

shape Intake
  goal: option<enum<\"calm\", \"focus\", \"sleep\">>  required
  email: string  required  format=\"email\"
  days: option<number>  min=1  max=7

component Onboarding
  state intake: Intake = Intake(goal=none, email=\"\", days=none)
  resource earlier: option<Intake> = response()

  on signed_up
    begin

  action begin
    nav = push(nav, path(\"form\"))

  action picked(goal: enum<\"calm\", \"focus\", \"sleep\">)
    intake = Intake(goal=some(goal), email=intake.email, days=intake.days)

  action typed(text: string)
    intake = Intake(goal=intake.goal, email=text, days=intake.days)

  action finish
    if valid(intake)
      submit(intake)
      exit

  view
    for e in stack(nav) key=e.id
      IntakeForm(answers=intake, picked=picked, typed=typed, finish=finish)  presentation=\"sheet\" swipe=none

component IntakeForm
  props
    answers: Intake
    picked: action(enum<\"calm\", \"focus\", \"sleep\">)
    typed: action(string)
    finish: action

  view
    column
      row
        button id=\"calm\" press=picked(\"calm\")
          text \"Calm\"
        button id=\"focus\" press=picked(\"focus\")
          text \"Focus\"
        button id=\"sleep\" press=picked(\"sleep\")
          text \"Sleep\"
      input id=\"email\" value=answers.email change=typed label=\"Email\" type=\"email\"
      if problem(answers.email) == some(\"format\")
        text \"That email does not look right.\" id=\"email_problem\"
      button id=\"finish\" press=finish disabled=(not valid(answers))
        text \"Finish\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// Types, values and operators, and tasks for the person to be back.
pub(super) const STREAK: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use app from \"nux/app\"

routes nav
  summary \"/\"

event client session_finished()

shape Goal
  minutes: number
  label: option<string>

fn doubled(x: number): number = x * 2

derive daily_minutes = 10

component Streak
  state sessions = 0
  state mood: enum<\"calm\", \"busy\"> = \"calm\"
  state note: option<string> = none
  state goal: option<Goal> = none
  state pause: duration = 500ms
  state last_seen: option<moment> = none
  state back_soon = false
  state reminders = 0  persist
  state reason: option<string> = none

  derive week = [20, 35, 15]
  derive grace = 30s
  derive reminder = 5m
  derive minutes = sessions * daily_minutes + doubled(1) - 2
  derive per_day = minutes / 7
  derive odd = sessions % 2 == 1
  derive steady = sessions >= 3 and sessions <= 30
  derive starting = sessions < 3 or sessions > 30
  derive changed = sessions != 0
  derive heading = match note { case some(note) => note, case none => \"Your week\" }
  derive goal_label = match goal { case some(aim) => (match aim.label { case some(named) => named, case none => \"\" }), case none => \"\" }
  derive first_day = match first(week) { case some(day) => day, case none => 0 }
  derive second_day = match week.at(1) { case some(day) => day, case none => 0 }
  derive count_text = odd ? \"An odd week\" : \"An even week\"
  derive mood_text = mood == \"calm\" ? \"Calm\" : \"Busy\"
  derive reason_text = match reason { case some(reason) => \"A reason of your own\", case none => \"No reason given\" }
  derive away = not app.open
  derive settled = false

  on session_finished
    count

  // A session ends: count it, and show the summary in a steady week.
  action count
    sessions = sessions + 1
    back_soon = true
    if steady
      nav = push(nav, path(\"summary\"))
    else
      mood = \"busy\"

  task welcome_back  when back_soon  needs ui
    change(greet)

  task remind  when back_soon  key=sessions
    every(1d, nudge)

  task lapse  when back_soon
    after(3d, give_up)

  action greet
    back_soon = false
    note = some(\"Welcome back\")

  action nudge
    reminders = reminders + 1

  action give_up
    back_soon = false
    exit

  action close
    match note
      case some(note)
        reminders = reminders + 1
      case none
        reminders = 0
    if mood == \"calm\"
      exit
    else
      mood = \"calm\"
      exit

  view
    for e in stack(nav) key=e.id
      Summary(heading=heading, mood=mood_text, reason=reason, close=close)  presentation=\"sheet\" swipe=\"close\"

component Summary
  props
    heading: string
    mood: string
    reason: option<string>
    close: action

  view
    column
      text heading id=\"heading\"
      if mood == \"Calm\"
        text \"A calm week\"
      else
        text mood
      match reason
        case some(reason)
          text reason
        case none
          text \"No reason given\"
      button id=\"close\" press=close
        text \"Close\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"a first session counts and stays quiet\"
  event session_finished
  expect state sessions == 1
  expect state mood == \"busy\"
  expect route none
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// Every tag the words page offers, a picture from its folder among them,
/// and each way a row of the stack presents its component.
pub(super) const TOUR: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
routes nav
  intro \"/\"
  details \"/details\"
  sounds \"/sounds\"
  timer \"/timer\"
  settings \"/settings\"

event client tour_opened()

component Tour
  on tour_opened
    start

  action start
    nav = push(nav, path(\"intro\"))

  action show_details
    nav = push(nav, path(\"details\"))

  action show_sounds
    nav = push(nav, path(\"sounds\"))

  action show_timer
    nav = push(nav, path(\"timer\"))

  action show_settings
    nav = push(nav, path(\"settings\"))

  view
    for e in stack(nav) key=e.id
      if e.name == \"intro\"
        Page(next=show_details)  presentation=\"push\"
      if e.name == \"details\"
        Page(next=show_sounds)  presentation=\"cover\"
      if e.name == \"sounds\"
        Page(next=show_timer)  presentation=\"fade\"
      if e.name == \"timer\"
        Page(next=show_settings)  presentation=\"none\"
      if e.name == \"settings\"
        Note(next=exit)  presentation=\"sheet\" swipe=\"next\"

component Page
  props
    next: action

  view
    scroll height=\"100%\"
      column
        row
          text \"A quick tour\"
        stack
          image \"assets/hero.jpg\" height=160 fit=\"cover\"
          box
            text \"Ten quiet minutes, every day.\"
        spacer
        button id=\"next\" press=next
          text \"Next\"

component Note
  props
    next: action

  view
    column
      text \"Sounds and reminders\"
      button id=\"next\" press=next
        text \"Done\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"the tour walks through every page\"
  event tour_opened
  expect route intro
  tap \"next\"
  expect route details
  tap \"next\"
  expect route sounds
  tap \"next\"
  expect route timer
  tap \"next\"
  expect route settings
  tap \"next\"
  expect ended
",
        },
    ],
    root: "main",
    assets: &[crate::Asset { path: "assets/hero.jpg", kind: crate::AssetKind::Picture { width: 1200, height: 800 }, bytes: 4_096 }],
    drawings: &[],
};

/// A row of the stack shown with `move` over the page beneath it: the
/// plan the person taps flies into the checkout, and back again.
pub(super) const MOVES: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
routes nav
  plans \"/\"
  checkout \"/checkout\"

event client plans_opened()

component Shop
  on plans_opened
    start

  action start
    nav = push(nav, path(\"plans\"))

  action show_checkout
    nav = push(nav, path(\"checkout\"))

  action step_back
    nav = back(nav)

  action landed
    nav = nav

  view
    for e in stack(nav) key=e.id
      if e.name == \"plans\"
        Plans(choose=show_checkout)  presentation=\"cover\"
      if e.name == \"checkout\"
        Checkout(close=step_back)  presentation=\"custom\" presentation-timing=\"380ms -primer-spring(0.2)\" presentationend=landed

component Plans
  props
    choose: action

  view
    column
      text \"Choose a plan\"
      button id=\"plan\" shared-element=\"plan\" press=choose
        text \"Yearly\"

component Checkout
  props
    close: action

  view
    column
      column id=\"plan\" shared-element=\"plan\"
        text \"Yearly\"
      text \"Billed once a year.\"
      button id=\"back\" press=close
        text \"Back\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"the plan moves into the checkout and back\"
  event plans_opened
  expect route plans
  tap \"plan\"
  expect route checkout
  tap \"back\"
  expect route plans
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A component marked `transferable`, used with the same `id` by a page
/// and by the `move` row over it: one living `Progress` flies, its count
/// kept.
pub(super) const TRANSFERS: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  plans \"/\"
  checkout \"/checkout\"

event client plans_opened()

component Shop
  on plans_opened
    start

  action start
    nav = push(nav, path(\"plans\"))

  action show_checkout
    nav = push(nav, path(\"checkout\"))

  action step_back
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == \"plans\"
        Plans(choose=show_checkout)  presentation=\"cover\"
      if e.name == \"checkout\"
        Checkout(close=step_back)  presentation=\"custom\"

component Progress transferable
  state taps = 0

  action tap
    taps = taps + 1

  view
    button press=tap
      text `${taps} taps`

component Plans
  props
    choose: action

  view
    column
      Progress shared-element=\"progress\"
      button id=\"next\" press=choose
        text \"Next\"

component Checkout
  props
    close: action

  view
    column
      Progress shared-element=\"progress\"
      button id=\"back\" press=close
        text \"Back\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A look: a theme, a font from the folder, styles, one with a `:checked`
/// part and one with a `:disabled` part, and elements that take them: two
/// radios in a radio group and a button, their words sized in `rem`, one
/// in the font.
pub(super) const PLANS: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use Plans from \"plans\"

routes nav
  plans \"/\"

event client opened()

component Shop
  on opened
    open

  action open
    nav = push(nav, path(\"plans\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Plans(close=close)  presentation=\"sheet\" swipe=\"continue\"
",
        },
        File {
            path: "plans.pr",
            text: "\
theme
  ink = \"light-dark(#1C2427, #F5F1EA)\"
  card = \"light-dark(#F5F1EA, #1C2427)\"

font \"Brand\" = \"assets/brand.ttf\"

style Card
  padding=16 border-radius=12 background-color=\"card\"
  :checked
    border-width=2 border-color=\"ink\"

style Cta
  padding=\"14 24\" background-color=\"ink\"
  :disabled
    background-color=\"card\"

component Plans
  props
    close: action

  state plan: enum<\"annual\", \"monthly\"> = \"monthly\"
  state chosen = false

  action pick(choice: enum<\"annual\", \"monthly\">)
    plan = choice
    chosen = true

  view
    column gap=12 padding-top=\"calc(env(safe-area-inset-top) + 16)\"
      column role=\"radiogroup\" label=\"Plan\" gap=12
        button id=\"annual\" role=\"radio\" checked=(chosen and plan == \"annual\") press=pick(\"annual\") class=Card
          text \"Annual\" color=\"ink\" font-size=\"1rem\" font-family=\"Brand\"
        button id=\"monthly\" role=\"radio\" checked=(chosen and plan == \"monthly\") press=pick(\"monthly\") class=Card
          text \"Monthly\" color=\"ink\"
      button id=\"continue\" label=\"Continue\" class=Cta color-scheme=\"dark\" disabled=(not chosen) press=close
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"choosing a plan lets the person continue\"
  event opened
  expect route plans
  tap \"annual\"
  tap \"continue\"
  expect ended
",
        },
    ],
    root: "main",
    assets: &[crate::Asset { path: "assets/brand.ttf", kind: crate::AssetKind::Font, bytes: 2_048 }],
    drawings: &[],
};

/// A page drawn where the person's device says: a test file whose first
/// line gives every test a size, and a test that starts dark at a larger
/// text size and turns light between its steps. The page's color is
/// written for light and for dark, and its title is sized in `rem`.
pub(super) const SETTINGS: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use Welcome from \"welcome\"

routes nav
  welcome \"/\"

event client opened()

component Hello
  on opened
    open

  action open
    nav = push(nav, path(\"welcome\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Welcome(close=close)  presentation=\"sheet\" swipe=\"close\"
",
        },
        File {
            path: "welcome.pr",
            text: "\
theme
  ink = \"light-dark(#1C2427, #F5F1EA)\"

component Welcome
  props
    close: action

  view
    column gap=12
      text \"Welcome\" id=\"title\" color=\"ink\" font-size=\"2rem\"
      button id=\"close\" press=close
        text \"Close\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
size 390x844

test \"the welcome opens in the dark at a larger text size\"
  prefer prefers-color-scheme dark
  text-size 23
  event opened
  expect route welcome
  prefer prefers-color-scheme light
  tap \"close\"
  expect ended
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A screen that configures device status bar and home indicator appearance.
pub(super) const SYSTEM_BARS: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column status-bar=\"light-content\" home-bar=\"auto-hide\" background-color=\"#101820\"
      text \"Hello\" color=\"#ffffff\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"home sets status-bar and home-bar\"
  event opened
  expect status-bar \"light-content\"
  expect home-bar \"auto-hide\"
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A list shown as rows: a `for` with its item, its index and its key,
/// each row a component handed the item and its place.
pub(super) const ROWS: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use Plans from \"plans\"

routes nav
  plans \"/\"

event client opened()

component Shop
  on opened
    open

  action open
    nav = push(nav, path(\"plans\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Plans(close=close)  presentation=\"sheet\" swipe=\"close\"
",
        },
        File {
            path: "plans.pr",
            text: "\
component Plans
  props
    close: action

  state picked = 0

  action pick(at: number)
    picked = at

  view
    column gap=12
      for name, index in [\"Yearly\", \"Monthly\"] key=name
        Plan(label=name, choose=pick(index))
      button id=\"close\" press=close
        text \"Close\"

component Plan
  props
    label: string
    choose: action

  view
    button press=choose
      text label
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"the plans close\"
  event opened
  expect route plans
  tap \"close\"
  expect ended
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A field the person types into: the username program, its `input`
/// with a `value`, a `change`, a `submit`, a `label`, a `placeholder` and
/// a `maxlength`, and tests that type into it.
pub(super) const FIELD: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use check_username from \"app\"

routes nav
  pick \"/\"

event client signup_started()

component Signup
  state name = \"\"
  state asked = \"\"
  resource check = check_username(name=asked)  when asked != \"\"
  derive checking = pending(check)
  derive answered = current(check) and asked == name
  derive taken = check.taken

  on signup_started
    begin

  task settle  when name != asked  key=name
    after(300ms, ask)

  action begin
    nav = push(nav, path(\"pick\"))

  action ask
    asked = name

  action rename(text: string)
    name = text

  action done
    exit

  view
    for e in stack(nav) key=e.id
      Pick(name=name, checking=checking, answered=answered, taken=taken, rename=rename, done=done)

component Pick
  props
    name: string
    checking: boolean
    answered: boolean
    taken: boolean
    rename: action(string)
    done: action

  view
    column
      text \"Pick a username\" id=\"title\"
      input id=\"name\" value=name change=rename submit=done label=\"Username\" placeholder=\"Your username\" maxlength=20 autofocus=true autocomplete=\"username\" return-key=\"done\"
        ::placeholder
          color=#8e8e93
      if checking
        text \"Checking.\" id=\"checking\"
      if answered and taken
        text \"That name is taken.\" id=\"taken\"
      if answered and not taken
        text \"That name is free.\" id=\"free\"
",
        },
        File {
            path: "app.pr",
            text: "\
shape Availability
  taken: boolean

source check_username(name: string): Availability  needs server
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"two names fast are one question\"
  event signup_started
  type \"name\" \"ada\"
  type \"name\" \"bea\"
  expect missing \"checking\"
  clock +300ms
  expect text \"checking\" == \"Checking.\"
  check_username answers taken=true
  expect text \"name\" == \"bea\"
  expect text \"taken\" == \"That name is taken.\"
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// At most three times for her: a condition on a count, read in the
/// root, of what the action records (`fixtures/track-and-count`).
pub(super) const HOW_OFTEN: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use app_opened from \"nux/app\"
use count, track from \"nuxie/person\"

routes nav
  offer \"/\"

component ThreeTimes
  resource shown = count(\"offer_shown\")

  on app_opened
    begin

  action begin
    if shown < 3
      track(\"offer_shown\")
      nav = push(nav, path(\"offer\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Offer(close=close)  presentation=\"sheet\" swipe=\"close\"

component Offer
  props
    close: action

  view
    column
      text \"A year of calm, at half the price.\"
      button id=\"close\" press=close
        text \"Not now\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"the offer shows, and is counted\"
  event app_opened
  expect route offer
  expect sent track name=\"offer_shown\"

test \"after three times, nothing starts\"
  given shown = 3
  event app_opened
  expect route none
  expect not sent track
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// An Experience with a goal line at the top of its root file
/// (`fixtures/goal-line`).
pub(super) const GOAL_LINE: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use app_opened from \"nux/app\"

goal \"$purchase_completed\" within 14d

routes nav
  offer \"/\"

component Calm
  on app_opened
    once(begin)

  action begin
    nav = push(nav, path(\"offer\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Offer(close=close)  presentation=\"sheet\" swipe=\"close\"

component Offer
  props
    close: action

  view
    column
      text \"A year of calm, at half the price.\"
      button id=\"close\" press=close
        text \"Not now\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"the offer opens once on app_opened\"
  event app_opened
  expect route offer
  tap \"close\"
  expect ended
  event app_opened
  expect route none
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// The drawing of Lucide's `x`, which `symbol "close"` draws, as the
/// examples hand it in: the line of `nux-cli/symbols/lucide.tsv`. The
/// compiler holds no drawing of its own; this one is an example's, as an
/// example's pictures are its asset rows.
pub(crate) const LUCIDE_X: crate::Drawing<'static> = crate::Drawing {
    set: "lucide",
    name: "x",
    width: 24.0,
    height: 24.0,
    body: "<path fill=\"none\" stroke=\"currentColor\" stroke-linecap=\"round\" stroke-linejoin=\"round\" stroke-width=\"2\" d=\"M18 6L6 18M6 6l12 12\"/>",
};

/// A note that closes with an icon: a `symbol` in a `button` that its
/// `label` names.
pub(super) const DRAWING: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  done \"/\"

event client finished()

component Finished
  on finished
    show

  action show
    nav = push(nav, path(\"done\"))

  view
    for e in stack(nav) key=e.id
      Done(close=exit)

component Done
  props
    close: action

  view
    column
      svg viewBox=\"0 0 24 24\" width=48 color=#16a34a
        title \"Done\"
        circle id=\"ring\" cx=12 cy=12 r=10 fill=\"none\" stroke=\"currentColor\" stroke-width=2
        path id=\"tick\" d=\"M7 12 L11 16 L17 8\" fill=\"none\" stroke=\"currentColor\" stroke-width=2
      button press=close
        text \"Close\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

pub(super) const ICON: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  note \"/\"

event client saved()

component Saved
  on saved
    show

  action show
    nav = push(nav, path(\"note\"))

  view
    for e in stack(nav) key=e.id
      Note(close=exit)  presentation=\"sheet\" swipe=\"close\"

component Note
  props
    close: action

  view
    row
      text \"Saved\"
      button id=\"close\" press=close label=\"Close\"
        symbol \"close\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[LUCIDE_X],
};

/// Motion: a `keyframes` block and the text that plays it, forever.
pub(super) const MOTION: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  note \"/\"

event client saved()

keyframes breathe
  50% opacity=0.4

component Saved
  on saved
    show

  action show
    nav = push(nav, path(\"note\"))

  view
    for e in stack(nav) key=e.id
      Note(close=exit)  presentation=\"sheet\" swipe=\"close\"

component Note
  props
    close: action

  view
    column
      text \"Saving…\" animation=\"breathe 1.6s ease-in-out infinite\"
      button id=\"close\" press=close
        text \"Close\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// Words that move one by one: the welcome line's last two words lowered
/// and faded by `nux/text`'s tags, its first two at rest.
pub(super) const TEXT_MOTION: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
use text-motion, text-range from \"nux/text\"

routes nav
  welcome \"/\"

event client signed_in()

component Back
  on signed_in
    show

  action show
    nav = push(nav, path(\"welcome\"))

  view
    for e in stack(nav) key=e.id
      Welcome(close=exit)

component Welcome
  props
    close: action

  view
    column
      text \"Welcome back to Pro\" id=\"hello\"
      text-motion target=\"hello\" y=12 opacity=0
        text-range unit=\"word\" modify-from=0.5
      button id=\"close\" press=close
        text \"Continue\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// Motion that ends: a line that rises once, and the action it runs when
/// it has, which shows the button to go on.
pub(super) const MOTION_ENDS: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  note \"/\"

event client saved()

keyframes rise
  from opacity=0

component Saved
  on saved
    show

  action show
    nav = push(nav, path(\"note\"))

  view
    for e in stack(nav) key=e.id
      Note(close=exit)  presentation=\"sheet\" swipe=\"close\"

component Note
  props
    close: action

  state ready = false

  action reveal
    ready = true

  view
    column
      text \"Your progress is saved.\" animation=\"rise 300ms ease-out\" animationend=reveal
      if ready
        button id=\"close\" press=close
          text \"Continue\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// Motion with a cue: a coin drops into a jar and the count goes up as it
/// lands, at the block's cue, before the coin settles.
pub(super) const MOTION_CUES: Program = Program {
    files: &[File {
        path: "main.pr",
        text: concat!(
            "\
routes nav
  jar \"/\"

event client rewarded()

keyframes drop
  0ms translate=\"0 -120\"
  450ms translate=\"0 0\" ",
            crate::cue_word!(),
            "=\"in_jar\"
  750ms translate=\"0 0\"

component Rewarded
  on rewarded
    show

  action show
    nav = push(nav, path(\"jar\"))

  view
    for e in stack(nav) key=e.id
      Jar(close=exit)  presentation=\"sheet\" swipe=\"close\"

component Jar
  props
    close: action

  state coins = 0

  action add_ten
    coins = coins + 10

  view
    column
      box width=24 height=24 background-color=#F5B700 animation=\"drop 750ms\" ",
            crate::animation_cue_word!(),
            "=add_ten
      text `${coins} coins`
      button id=\"close\" press=close
        text \"Done\"
"
        ),
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// An `animator`: a mascot that idles until the person buys, then cheers
/// as "Welcome to Pro" shows, while a badge sparkles on a layer of its
/// own; each cheer is counted as it starts.
pub(super) const CHEER: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  pro \"/\"

event client upgraded()

keyframes idle
  \"mascot\"
    0ms translate=\"0 0\"
    600ms translate=\"0 -6\"

keyframes cheer
  \"mascot\"
    0ms scale=1
    300ms scale=1.2
  \"welcome\"
    0ms opacity=0
    300ms opacity=1

keyframes rest
  \"badge\"
    0ms rotate=0
    100ms rotate=0

keyframes sparkle
  \"badge\"
    0ms rotate=0
    900ms rotate=360

component Upgrade
  on upgraded
    show

  action show
    nav = push(nav, path(\"pro\"))

  view
    for e in stack(nav) key=e.id
      Pro(close=exit)  presentation=\"sheet\" swipe=\"close\"

component Pro
  props
    close: action

  state bought = false
  state cheers = 0

  action buy
    bought = true

  action cheered
    cheers = cheers + 1

  animator
    layer mascot
      entry
        to idle
      state idle animation=\"idle infinite alternate\"
        to cheer when=bought duration=200ms
      state cheer animation=\"cheer\" entered=cheered
        to idle when=(not bought) exit-time=100%
    layer badge
      entry
        to still
      any
        to shine when=bought
      state still animation=\"rest\"
      state shine animation=\"sparkle infinite\"

  view
    column
      text \"Pip\" id=\"mascot\"
      text \"Welcome to Pro\" id=\"welcome\" opacity=0
      text \"★\" id=\"badge\"
      button id=\"buy\" press=buy
        text \"Go Pro\"
      button id=\"close\" press=close
        text \"Close\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A controlled snapped pager and programmatic jump list: `snap`, `snap-align`,
/// `index`, `change` and `scroll-to`.
pub(super) const MOTION_SCROLL_SNAP: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  tour \"/\"

event client opened()

component App
  on opened
    show

  action show
    nav = push(nav, path(\"tour\"))

  view
    for e in stack(nav) key=e.id
      Tour()  presentation=\"cover\"

component Tour
  state page = 0
  state list_y = 240

  action set_page(next: number)
    page = next

  action jump_top
    list_y = 0

  view
    column height=\"100%\"
      scroll id=\"pages\" axis=\"x\" snap=\"page\" snap-align=\"center\" index=page change=set_page height=200
        row height=\"100%\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"One\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"Two\"
      scroll id=\"feed\" flex=1 scroll-to=list_y
        column
          button id=\"top\" press=jump_top
            text \"Top\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A paywall whose header shrinks as the plans scroll: `scroll-timeline`,
/// `animation-timeline` and `animation-range`.
pub(super) const MOTION_SCROLL: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  paywall \"/\"

event client opened()

keyframes shrink
  0% padding-top=40 padding-bottom=40
  100% padding-top=12 padding-bottom=12

component App
  on opened
    show

  action show
    nav = push(nav, path(\"paywall\"))

  view
    for e in stack(nav) key=e.id
      Paywall(close=exit)  presentation=\"cover\"

component Paywall
  props
    close: action

  view
    column height=\"100%\"
      box id=\"header\" animation=\"shrink linear\" animation-timeline=\"--plans\" animation-range=\"0 160\"
        text \"Choose a plan\"
      scroll flex=1 scroll-timeline=\"--plans y\"
        column
          text \"Annual\"
          text \"Monthly\"
          button id=\"close\" press=close
            text \"Not now\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A card that swipes right to accept or left to skip while a backdrop fades
/// along its drag: `swiperight`, `swipeleft`, `-primer-drag-timeline`.
pub(super) const MOTION_DRAG: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  offer \"/\"

event client opened()

keyframes fade
  0% opacity=0.2
  100% opacity=1

component App
  on opened
    show

  action show
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      Offer(close=exit)  presentation=\"cover\"

component Offer
  props
    close: action

  state choice = \"none\"

  action accept
    choice = \"accepted\"

  action skip
    choice = \"skipped\"

  view
    column height=\"100%\"
      box id=\"backdrop\" animation=\"fade linear\" animation-timeline=\"--swipe\" animation-range=\"0 160\"
        text choice
      box id=\"card\" swiperight=accept swipeleft=skip swipe-mode=\"throw\" swipe-threshold=110 drag-cross-axis=0.35 -primer-drag-timeline=\"--swipe x\"
        text \"Offer\"
      button id=\"close\" press=close
        text \"Close\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// An element inside an `if` that plays an exit animation as it leaves.
pub(super) const MOTION_EXIT: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  home \"/\"

event client started()

keyframes fade_out
  0% opacity=1
  100% opacity=0

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state open = true
  action hide
    open = false
  view
    column
      if open
        text \"Leaving\" -primer-exit-animation=\"fade_out 200ms ease-in\"
      button press=hide
        text \"Hide\"
      button press=close
        text \"Close\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// An experiment with a split and a holdout: held-out people read `none` and
/// see nothing.
pub(super) const EXPERIMENT_SPLIT: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
use app_opened from \"nux/app\"
use assigned, exposed from \"nuxie/experiments\"

routes nav
  welcome \"/\"

component Intro
  resource headline: option<enum<\"calm\", \"sleep\">> = assigned(\"headline\", split=\"72 18\", holdout=10)
  derive headline_text = match headline { case some(v) => v == \"calm\" ? \"Ten quiet minutes, every day.\" : \"Fall asleep in ten minutes.\", case none => \"\" }

  on app_opened
    start

  action start
    exposed(\"headline\")
    if headline != none
      nav = push(nav, path(\"welcome\"))

  action close
    exit

  view
    for e in stack(nav) key=e.id
      Welcome(headline=headline_text, close=close)  presentation=\"sheet\" swipe=\"close\"

component Welcome
  props
    headline: string
    close: action

  view
    column
      text headline id=\"title\"
      button id=\"close\" press=close
        text \"Begin\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"a person in the calm version sees its words\"
  given headline = some(\"calm\")
  event app_opened
  expect route welcome
  expect text \"title\" == \"Ten quiet minutes, every day.\"
  expect sent exposed name=\"headline\"

test \"a held-out person sees nothing\"
  given headline = none
  event app_opened
  expect route none
  expect sent exposed name=\"headline\"
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A recording of the Experience: a phone playing a take, a camera, sound
/// and export settings from `nux/recording`.
pub(super) const RECORDING: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
use recording-device, recording-camera, recording-audio, recording-export from \"nux/recording\"

routes nav
  welcome \"/\"

event client signed_up()

component App
  on signed_up
    start

  action start
    nav = push(nav, path(\"welcome\"))

  view
    for e in stack(nav) key=e.id
      Welcome(close=exit)

component Welcome
  props
    close: action

  view
    column
      text \"Welcome\" id=\"title\"
      button id=\"close\" press=close
        text \"Begin\"

take departure
  event signed_up
  tap \"close\"
  expect ended

keyframes timeline
  \"headline\"
    0s opacity=0
    600ms opacity=1

component Launch
  view
    column width=360 height=640 animation=\"timeline\"
      recording-device id=\"phone\" take=departure shadow=\"soft\"
      text \"Welcome\" id=\"headline\"
      recording-camera id=\"camera\" target=\"title\" target-device=\"phone\"
      recording-audio id=\"theme\" file=\"assets/theme.m4a\"
      recording-export poster=1.2s
",
    }],
    root: "main",
    assets: &[crate::Asset { path: "assets/theme.m4a", kind: crate::AssetKind::Other, bytes: 1024 }],
    drawings: &[],
};

pub(super) const VIDEO_CLIP: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  welcome \"/\"

event client app_opened()

component Welcome
  on app_opened
    show

  action show
    nav = push(nav, path(\"welcome\"))

  view
    for e in stack(nav) key=e.id
      Intro(close=exit)

component Intro
  props
    close: action

  view
    column gap=16
      video \"assets/intro.mp4\" poster=\"assets/intro.jpg\" autoplay=true muted=true loop=true fit=\"cover\" width=320 height=180
      button press=close
        text \"Begin\"
",
    }],
    root: "main",
    assets: &[
        crate::Asset { path: "assets/intro.jpg", kind: crate::AssetKind::Picture { width: 1280, height: 720 }, bytes: 4_096 },
        crate::Asset { path: "assets/intro.mp4", kind: crate::AssetKind::Video { width: 1280, height: 720 }, bytes: 65_536 },
    ],
    drawings: &[],
};

/// A `video` with reactive playback controls (`paused=`, `volume=`, `audio=`,
/// `playback-rate=`, `current-time=`) and playback events (`ended=`, `pause=`,
/// `playing=`, `timeupdate=`, `durationchange=`).
pub(super) const VIDEO_PLAYBACK: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  player \"/\"

event client app_opened()

component App
  on app_opened
    show

  action show
    nav = push(nav, path(\"player\"))

  view
    for e in stack(nav) key=e.id
      Player

component Player
  state is_paused: boolean = true
  state vol: number = 0.8
  state speed: number = 1.0
  state seek_to: number = 0
  state elapsed: number = 0
  state total: number = 0

  action toggle
    is_paused = not is_paused

  action on_pause
    is_paused = true

  action on_playing
    is_paused = false

  action on_ended
    is_paused = true

  action on_time(t: number)
    elapsed = t

  action on_duration(d: number)
    total = d

  view
    stack width=320 height=180
      video \"assets/intro.mp4\" paused=is_paused volume=vol audio=\"duck\" playback-rate=speed current-time=seek_to press=toggle pause=on_pause playing=on_playing ended=on_ended timeupdate=on_time durationchange=on_duration width=320 height=180
",
    }],
    root: "main",
    assets: &[
        crate::Asset { path: "assets/intro.mp4", kind: crate::AssetKind::Video { width: 1280, height: 720 }, bytes: 65_536 },
    ],
    drawings: &[],
};

/// A plan card that darkens, dims and shrinks slightly while pressed: `:active`
/// and `-primer-press-scale`.
pub(super) const ACTIVE_LOOK: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  plans \"/\"

event client opened()

style PlanCard
  padding=16
  background-color=#204080
  :active
    background-color=#102040
    opacity=0.85
    -primer-press-scale=0.97

component App
  on opened
    show

  action show
    nav = push(nav, path(\"plans\"))

  action leave
    exit

  view
    for e in stack(nav) key=e.id
      Plans(close=leave)  presentation=\"cover\"

component Plans
  props
    close: action

  view
    column height=\"100%\"
      box id=\"card\" class=PlanCard press=close
        text \"Annual\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A take that uses every gesture step and pacing word: `wait`, `press`,
/// `tap ... twice`, `swipe` in all four directions, `flick`, `scroll`,
/// `drag`, `pull sheet`, `back`, and `hold=`, `duration=`, `at=`, `from=`.
pub(super) const TAKE_PACING: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  offer \"/\"
  details \"/details\"

event client opened()

keyframes fade
  0% opacity=0.2
  100% opacity=1

component App
  on opened
    show

  action show
    nav = push(nav, path(\"offer\"))

  action open_details
    nav = push(nav, path(\"details\"))

  action close_sheet
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == \"offer\"
        Offer(open_details=open_details, close=exit)  presentation=\"cover\"
      if e.name == \"details\"
        Details(close=close_sheet)  presentation=\"sheet\" swipe=\"close\"

component Offer
  props
    open_details: action
    close: action

  state choice = \"none\"

  action accept
    choice = \"accepted\"

  action skip
    choice = \"skipped\"

  view
    column height=\"100%\"
      box id=\"backdrop\" animation=\"fade linear\" animation-timeline=\"--swipe\" animation-range=\"0 160\"
        text choice id=\"choice\"
      scroll id=\"feed\" flex=1
        column
          box id=\"card\" swiperight=accept swipeleft=skip swipe-mode=\"throw\" swipe-threshold=110 drag-cross-axis=0.35 -primer-drag-timeline=\"--swipe x\"
            text \"Offer\"
          button id=\"more\" press=open_details
            text \"More\"
          button id=\"close\" press=close
            text \"Close\"

component Details
  props
    close: action

  view
    column
      text \"Details\" id=\"heading\"
      button id=\"close\" press=close
        text \"Done\"

take walkthrough
  event opened
  wait 500ms
  scroll \"feed\" by 0 -120 duration=400ms from=0.5 0.8
  flick \"feed\" up
  flick \"feed\" down
  drag \"card\" by 80 0 duration=300ms
  swipe \"card\" right 0.7 duration=350ms
  swipe \"card\" left
  press \"more\" hold=600ms
  pull sheet by 0 120 duration=300ms
  back at=12s
  tap \"more\" twice
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A component with `toggle`, `slider`, `select`/`option`, and `appearance=`.
pub(super) const CONTROLS: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state alerts = true
  state volume = 50
  state plan = \"pro\"

  action set_alerts(on: boolean)
    alerts = on
  action set_volume(v: number)
    volume = v
  action set_plan(code: string)
    plan = code

  view
    column gap=12
      toggle id=\"alerts\" checked=alerts change=set_alerts label=\"Alerts\" appearance=\"platform\"
      slider id=\"vol\" value=volume min=0 max=100 step=5 change=set_volume label=\"Volume\"
      select id=\"plan\" value=plan change=set_plan label=\"Plan\" placeholder=\"Choose a plan\"
        option \"Free\" value=\"free\"
        option \"Pro\" value=\"pro\"
      progress id=\"done\" value=volume max=100 label=\"Completion\"
      keep if alerts
        text \"Alerts enabled\"
",
    },
    File {
        path: "main.test.pr",
        text: "\
test \"controls respond to tap, slide, and select\"
  event started
  tap \"alerts\"
  slide \"vol\" 75
  select \"plan\" \"free\"
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// Top-level `haptic` tokens, imperative `haptic` action statements, `keyframes`
/// `haptic` sensory tracks, and `expect haptic` / `expect not haptic` test assertions.
pub(super) const HAPTICS: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
haptic confirm_tap = \"success\" intensity=0.8

haptic celebrate_burst
  0ms duration=30ms intensity=0.8
  150ms duration=20ms

keyframes celebrate
  0ms opacity=0
  300ms opacity=1
  haptic \"celebrate_burst\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action confirm
    haptic \"confirm_tap\"
    haptic \"light\" intensity=0.5
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(confirm=confirm, close=close)

component Home
  props
    confirm: action
    close: action
  view
    column
      text \"Ready\" animation=\"celebrate\"
      button id=\"confirm\" press=confirm
        text \"Confirm\"
      button id=\"close\" press=close
        text \"Close\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"haptic fires on confirm\"
  event started
  expect not haptic
  tap \"confirm\"
  expect haptic \"confirm_tap\" intensity=0.8
  expect haptic \"light\" intensity=0.5
  tap \"close\"
  expect ended
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

/// A program declaring a bounded exported operation (`export operation`).
pub(super) const EXPORTED_OPERATION: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
shape Greeting
  label: string

export operation greet(name: string): Greeting
  let text_label = name
  Greeting(label=text_label)

event client started()

component App
  on started
    done
  action done
    exit
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

pub(super) const NEEDS_EXAMPLE: Program = Program {
    files: &[File {
        path: "main.pr",
        text: "\
shape PingResult
  ok: boolean

send ping(): PingResult  needs ops.ping

event client started()

component App
  mutation res: PingResult

  on started
    run

  action run
    send res = ping()
    exit
",
    }],
    root: "main",
    assets: &[],
    drawings: &[],
};

pub(super) const PROVIDE_EXAMPLE: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
event client started()

component App
  state ok = false

  on started
    mark

  action mark
    ok = true
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"runs with provided capabilities\"
  provide ui, client
  event started
  expect state ok == true
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

pub(super) const PARSE_NUMBERS: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
component App
  state month = \"04\"
  state count = \"-42\"
  state ratio = \"3.5\"
  derive mm = parse_digits(month, 2) ?? 0
  derive n = parse_int(count) ?? 0
  derive r = parse_number(ratio) ?? 0
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"parses numbers\"
  expect state mm == 4
  expect state n == -42
  expect state r == 3.5
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

pub(super) const OVERLAY_AND_FOCUS: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state show_tip = false
  state email = \"\"
  state focused: option<enum<\"email\">> = none

  action toggle_tip
    show_tip = not show_tip

  action close_tip
    show_tip = false

  action set_email(v: string)
    email = v

  action focus_email
    focused = \"email\"

  action clear_focus
    focused = none

  view
    column
      button id=\"info\" anchor=\"--info\" press=toggle_tip
        text \"Info\"
      if show_tip
        overlay id=\"tip\" anchor=\"--info\" placement=\"bottom-start\" offset=8 flip=true dismiss=close_tip trap-focus=false
          box
            text \"Billed annually.\"
      input id=\"email\" label=\"Email\" value=email change=set_email focus=(focused == some(\"email\")) blur=clear_focus
      button id=\"go\" press=focus_email
        text \"Focus\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"overlay and focus\"
  event opened
  tap \"info\"
  expect has \"tip\"
  press key \"Escape\"
  expect missing \"tip\"
  focus \"email\"
  expect focused \"email\"
  blur \"email\"
  expect focused none
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};

pub(super) const TAGGED_ENUMS: Program = Program {
    files: &[
        File {
            path: "main.pr",
            text: "\
enum Panel
  closed
  creating(draft: string)

routes nav
  home \"/\"

event client opened()

component App
  state panel: Panel = closed

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action start_note
    panel = creating(\"Notes\")

  action clear_if_creating
    if case creating(draft) = panel
      if draft != \"\"
        panel = Panel.closed

  derive label = match panel { case closed => \"Closed\", case creating(draft) => draft }
  derive active = panel is creating

  view
    for e in stack(nav) key=e.id
      Home(panel=panel, label=label, active=active, on_start=start_note, on_clear=clear_if_creating)

component Home
  props
    panel: Panel
    label: string
    active: boolean
    on_start: action
    on_clear: action

  view
    column
      text label id=\"label\"
      if case creating(draft) = panel
        text draft id=\"draft\"
      if active
        button id=\"clear\" press=on_clear
          text \"Clear\"
      else
        button id=\"start\" press=on_start
          text \"New\"
",
        },
        File {
            path: "main.test.pr",
            text: "\
test \"tagged enum transitions\"
  event opened
  expect state panel is closed
  tap \"start\"
  expect state panel is creating
  expect state panel == creating(\"Notes\")
  tap \"clear\"
  expect state panel == Panel.closed
",
        },
    ],
    root: "main",
    assets: &[],
    drawings: &[],
};
