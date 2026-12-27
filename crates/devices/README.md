# sillar-devices

The browser side of the devices of the machine: which document may ask, what is running for whom and what
is sent to each renderer. No I/O and no processes: `sillar-host` says which pages are seen, asks the
interface for the permission and sends what this crate leaves in its outbox.

## Allowed dependencies
`sillar-protocol`, `sillar-sys-devices` (the traits of the providers), `sillar-url`.

## Public interface
`location`: `allowed` (secure context, opaque origins, `Permissions-Policy`) and `Location` (the requests
of `navigator.geolocation` and the subscription to the provider); `gamepad`: `Gamepads` (which documents
want the game pads and what each one is told, and the thread that reads them while one of them is on screen);
`sensors`: `Sensing` (which documents read which motion sensor, how often, and the rounding of what is read);
`speech`: `Speaking` (the queue of utterances of every document and the list of voices); `Devices`, all of that together, `Report`, what the provider threads say, and `Providers`, where the devices come
from. With the `pruebas` feature, `location::fake`, `gamepad::fake`, `sensors::fake` and `speech::fake`.

## Security invariants
- Nothing is asked of a provider before the permission, nor while no granted request is on screen.
- A document learns nothing about any pad until a button is pressed while it is on screen, and nothing while
  it is hidden.
- A renderer only reaches its own requests, by the page and document the browser knows it has.
- Only a document the user touched speaks, and it only commands its own utterances (`cancel` also removes another
  document's paused one, which would hold everybody); queues are bounded.
- Sensor readings only reach a document whose origin matches that of the document with the keyboard (`sillar-host`
  says so through the `visible` closure).
- Sensors are read only while a page on screen wants them, rounded and at most 60 times a second.
- Requests are limited per page and in total.

## How to test
`cargo test -p sillar-devices`. No test ever asks the system for the real location, pads, sensors or voices, and none makes a sound.
