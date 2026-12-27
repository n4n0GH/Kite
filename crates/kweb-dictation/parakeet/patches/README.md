Firefox's patches to parakeet.cpp, unchanged, from Firefox 162
(`third_party/parakeet.cpp/parakeet-*.patch` in its source): the ones that change what the
engine does or has. They are Mozilla's, under the Mozilla Public License 2.0
(<https://mozilla.org/MPL/2.0/>); parakeet.cpp and ggml are under the MIT licence. With them
the same recordings give the same words here as in Firefox.

They are applied in this order (`../prepare.sh`): `fd-loading`, `no-drwav`, `stream-words`,
`chunk-samples`, `end-utterance`, `eou-reset-encoder`. Left out are those for building
Firefox (no C++ exceptions), for its memory report and for several threads at once.
