# Tasks

- [x] 1.1 Tunnel on the general port, tokens bound to the phone's key; verify: tests against running listeners with wrong keys, tokens, headers and algorithms
- [x] 1.2 Server's key in the web UI and on the command line; verify: browser, command line
- [x] 1.3 App: connection through the ordinary address, sign-in, questions; verify: tests with a server that refuses, a proxy, a wrong key, an unknown certificate
- [x] 1.4 Phone port without a proxy; verify: tests, a full sync against a real server
- [x] 1.5 Against the real image: straight over http, behind Traefik, Caddy and nginx as HTTP proxies, https with an unknown certificate, nginx without the headers; verify: a full sync each, and no password, token or document in the bytes that a relay recorded
- [ ] 1.6 On a real phone
