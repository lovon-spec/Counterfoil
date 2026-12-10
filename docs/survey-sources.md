# Sources for "What the locks stand on"

The survey film (`docs/media/survey-film.mp4`) and its poster (`docs/media/survey-map.png`) make a claim in almost every frame. This page lists each claim, how the film marks it, and where it was checked. Everything was checked on 9 December 2026, the date the film carries. If the record changes, the film and this page should change together: edit the sheet under `docs/media/source/survey`, update the entry here, and run `build.sh`.

This page: <https://github.com/lovon-spec/counterfoil/blob/main/docs/survey-sources.md>

## How claims are marked

The film stamps its claims so that what is proved, what is published and what is only rumoured do not blur. The same words are used below.

| Mark | Meaning |
|---|---|
| Proven | A mathematical proof exists. |
| Published | A paper, code, measurement or a named person's own post that anyone can read. |
| On paper only | Published, but with no practical effect at real key sizes. |
| Official | A statement or decision by a government, a standards body or a vendor. |
| Confirmed, methods withheld | Stated by the parties themselves; the details are not public. |
| Expert review, expert consensus | The assessment of named experts, or a survey of them. |
| Reported | Press reports that cite unnamed sources. |
| Unverified | Rumour. No evidence was published. |
| Struck out, deleted | Withdrawn by its own author. |
| Our reading | Our own judgement or estimate, not a sourced fact. |
| What if | A hypothetical, shown to explain a consequence. |

Times in the headings are where each sheet starts in the film.

## Title (0:00)

- **In November 2026 a rumour went round that an AI had learned to pick the locks.** Unverified.  
  [Alex Thorn's trace of where the rumour started](https://x.com/intangiblecoins/status/2126856274004353453) (X, 29 Nov 2026); [Scott Aaronson's blog comment of 24 Nov 2026](https://scottaaronson.blog/?p=10362#comment-2044495), which he later struck out.

## Sheet I. Every lock is a bet (0:16)

- **A real key is a number 617 digits long.** Published.  
  The digits on the tape are RSA-2048, the largest of the RSA challenge numbers. It has never been factored. [Wikipedia: RSA numbers](https://en.wikipedia.org/wiki/RSA_numbers#RSA-2048).
- **The best known method would keep the largest computers busy for millions of years.** Our reading.  
  An estimate from the scaling in [Cognition's write-up of RSA-260](https://cognition.com/blog/factoring-rsa-260): RSA-2048 is about 90 billion times the work of RSA-260, which took 13.5 GPU-years. That is about a trillion GPU-years.
- **Nobody has proved these puzzles are hard.** Expert consensus.  
  [Lance Fortnow, "Cryptography Primer"](https://blog.computationalcomplexity.org/2026/12/cryptography-primer.html) (Dec 2026); [Scott Aaronson, "Every call"](https://scottaaronson.blog/?p=10387) (27 Nov 2026).

## Sheet II. What stands on what (1:00)

- **Websites agree their keys on a curve and a lattice together, and prove who they are with a certificate on RSA or a curve.** Published.  
  The key exchange is X25519 with ML-KEM-768 ([RFC 10024](https://www.rfc-editor.org/rfc/rfc10024)). [Cloudflare blog, 1 Dec 2026](https://blog.cloudflare.com/pq-is-still-safe/); [count of the certificates logged in November 2026](https://ctlogs.dev/blog/post-quantum-tls-certificates).
- **RSA signs four in ten new website certificates.** Published.  
  39.4% of the certificates logged in November 2026 carried RSA-2048 keys, and 42.8% RSA keys of any size. Same [count](https://ctlogs.dev/blog/post-quantum-tls-certificates); it is one third party's measurement.
- **RSA also carries software updates, passports and older encrypted mail.** Published.  
  [Microsoft on its signing algorithms and post-quantum plans](https://techcommunity.microsoft.com/blog/microsoft-security-blog/post-quantum-cryptography-apis-now-generally-available-on-microsoft-platforms/4469093); [RFC 9580, OpenPGP](https://www.rfc-editor.org/rfc/rfc9580). For passports the standard is ICAO Doc 9303, which was not re-opened on the day.
- **Elliptic curves carry the key exchange behind nearly all web traffic and chats, passkeys, and every Bitcoin and Ethereum wallet.** Published.  
  [Signal's PQXDH specification](https://signal.org/docs/specifications/pqxdh/); [Apple on iMessage PQ3](https://security.apple.com/blog/imessage-pq3/); [W3C Web Authentication](https://www.w3.org/TR/webauthn-2/) for passkeys; [Google Quantum AI's whitepaper on elliptic-curve cryptocurrencies](https://quantumai.google/static/site-assets/downloads/cryptocurrency-whitepaper.pdf) for the two chains.
- **AES scrambles the data; SHA-2 fingerprints it, and mines Bitcoin.** Published.  
  [The Bitcoin whitepaper](https://bitcoin.org/bitcoin.pdf).

## Sheet III. Ground that gave way (2:00)

- **DES: every key tried in 56 hours by a purpose-built machine, 1998.** Published.  
  [Electronic Frontier Foundation press release](https://www.eff.org/press/releases/eff-des-cracker-machine-brings-honesty-crypto-debate).
- **MD5: two files with one fingerprint, 2004.** Published.  
  [Wang, Feng, Lai and Yu](https://eprint.iacr.org/2004/199).
- **SHA-1: the same flaw, 2017.** Published.  
  [SHAttered](https://shattered.io/).
- **RC4, 1987 to 2015: its output was not random enough.** Published.  
  [RFC 7465, which prohibits RC4 in TLS](https://www.rfc-editor.org/rfc/rfc7465).
- **Rainbow: broken in a weekend on a laptop, 2022.** Published.  
  [Ward Beullens, "Breaking Rainbow Takes a Weekend on a Laptop"](https://eprint.iacr.org/2022/214). The figure is for the smallest parameter set.
- **SIKE: broken in about an hour on one processor core, 2022.** Published.  
  [Castryck and Decru, "An efficient key recovery attack on SIDH"](https://eprint.iacr.org/2022/975). The hour is for the smallest parameter set, in the first version of the paper.
- **HAWK: withdrawn in July 2026 after an attack found by an AI model in about sixty hours of work.** Published.  
  [Anthropic, "Discovering cryptographic weaknesses with Claude"](https://www.anthropic.com/research/discovering-cryptographic-weaknesses) (28 Jul 2026); [NIST's page for the additional signature schemes](https://csrc.nist.gov/projects/pqc-dig-sig/round-3-additional-signatures), which records the withdrawal.

## Sheet IV. The threat that was planned for (2:40)

- **Shor's algorithm, 1994, would undo factoring and every elliptic curve.** Published.  
  [Peter Shor's paper](https://arxiv.org/abs/quant-ph/9508027).
- **Hashes and ciphers would lose some margin, and stand.** Published.  
  [Grover's algorithm](https://arxiv.org/abs/quant-ph/9605043) gives only a square-root speed-up.
- **The largest number Shor's algorithm has honestly factored on real hardware is 15.** Expert consensus.  
  [Craig Gidney on why larger "records" do not count](https://algassert.com/post/2500) (30 Aug 2025).
- **Qubits needed for RSA-2048: 20 million (2019), under 1 million (2025), under 100,000 (2026).** On paper only.  
  [Gidney and Ekerå, 2019](https://arxiv.org/abs/1905.09749); [Gidney, 2025](https://arxiv.org/abs/2505.15917); [Iceberg Quantum, 2026](https://arxiv.org/abs/2602.11457). The last needs long-range connections that no machine has.
- **Machines built so far: about 100 to 1,000 working qubits.** Published.  
  [Google's Willow, 105 qubits](https://arxiv.org/abs/2408.13687); [Quantinuum's Helios, 98 qubits](https://www.quantinuum.com/blog/introducing-helios-the-most-accurate-quantum-computer-in-the-world); [IBM's Condor, 1,121 qubits](https://www.ibm.com/quantum/blog/quantum-roadmap-2033).
- **A 28–49% chance of such a machine within ten years.** Expert consensus.  
  [Global Risk Institute, Quantum Threat Timeline Report](https://globalriskinstitute.org/publication/quantum-threat-timeline-report-2025b/): a survey of 26 experts, published 9 Mar 2026.
- **New locks were standardised in 2024: ML-KEM, ML-DSA and SLH-DSA. HQC was chosen in 2025 and is not yet a standard.** Official.  
  [FIPS 203](https://csrc.nist.gov/pubs/fips/203/final), [FIPS 204](https://csrc.nist.gov/pubs/fips/204/final), [FIPS 205](https://csrc.nist.gov/pubs/fips/205/final); [NIST on choosing HQC](https://www.nist.gov/news-events/news/2025/03/nist-selects-hqc-fifth-algorithm-post-quantum-encryption).
- **73% of the human web traffic Cloudflare sees uses a curve and a lattice together.** Published.  
  Cloudflare's own measurement: [blog of 1 Dec 2026](https://blog.cloudflare.com/pq-is-still-safe/); ["Project Quantum Leap"](https://blog.cloudflare.com/project-quantum-leap/) (3 Dec 2026).
- **Post-quantum certificates issued in November 2026: none.** Published.  
  [The same count of logged certificates](https://ctlogs.dev/blog/post-quantum-tls-certificates).
- **The official dates were 2030 for the first step and 2035 for the last.** Official.  
  [US Executive Order 14412](https://www.whitehouse.gov/presidential-actions/2026/06/securing-the-nation-against-advanced-cryptographic-attacks/) (22 Jun 2026): key exchange by the end of 2030. [NIST IR 8547](https://csrc.nist.gov/pubs/ir/8547/final): RSA and elliptic curves disallowed after 2035.

## Sheet V. Autumn 2026 (3:36)

Every quotation on this sheet is verbatim.

- **July: an AI model breaks HAWK.** Published. See Sheet III.  
- **September: two record factorizations, RSA numbers of 862 and 896 bits, by software that AI agents wrote and ran.** Published.  
  [Cognition on RSA-260](https://cognition.com/blog/factoring-rsa-260); [Stephen Weis on RSA-896](https://saweis.net/posts/rsa-896.html). Both say the method is the number field sieve of the 1990s and that keys of 2048 bits are not affected.
- **October: "The Exponential Time Hypothesis is False". Two machine-written proofs a day apart, checked by computer, with human review under way.** On paper only.  
  [OpenAI's paper](https://github.com/openai/math/blob/main/preprints/The-Exponential-Time-Hypothesis-is-False-October-25-2026/paper.pdf); [Anthropic's](https://github.com/anthropics/formal-math/tree/main/eth); [the examination led by the hypothesis's own authors](https://ethdiscussion.blog/2026/10/26/eth-refutation-examination-and-discussion/).
- **Rumours of 15, 21 and 24 November: a lab has broken ECDSA; fast factoring is close; P = NP has been proved in a lab.** Unverified.  
  As traced by [Alex Thorn](https://x.com/intangiblecoins/status/2126856274004353453). The original posts were not opened.
- **Scott Aaronson: "…a rumor is a rumor is a rumor…"** Struck out by its author.  
  He passed on the factoring rumour in [a blog comment on 24 Nov](https://scottaaronson.blog/?p=10362#comment-2044495), then struck it out. The words quoted are from the note he added beneath it.
- **Anthropic, 30 November: four papers on lattices, found by its AI models. A quantum algorithm against one family of lattice problems; by its own account not practical.** On paper only.  
  [The papers](https://github.com/anthropics/formal-math/tree/main/lattices); [Anthropic's announcement](https://x.com/AnthropicAI/status/2127538548119339339).
- **Review by 21 cryptographers: "…the scale of the new attack is galactic." It "falls far short of compromising the current NIST standards".** Expert review.  
  [Cryptography Incident Review Group, initial assessment](https://cirg.org/statements/1/) (30 Nov 2026); the members are listed at [cirg.org](https://cirg.org/).
- **National Security Agency, 2 December: "Frontier SI companies have engaged with the U.S. government to responsibly disclose recent discoveries that impact the security of some cryptographic systems currently in use."** Official.  
  [NSA press release](https://www.nsa.gov/Press-Room/Press-Releases-Statements/Press-Release-View/Article/4662430/nsa-advises-immediate-transition-to-post-quantum-cryptography-to-protect-nation/). nsa.gov refuses automated readers, so the text was taken from the Internet Archive's copy. "SI" is the US government's term for frontier AI.
- **National Cyber Director, NSA and CISA, 2 December: "…do not present an immediate and widespread threat…"** Official.  
  [Joint statement](https://www.cisa.gov/news-events/news/joint-statement-recent-advances-cryptographic-and-cybersecurity-capabilities).
- **Matthew Prince, Cloudflare's chief executive, 3 December: "Yes, we were briefed on something. Yes, it's a big deal."** Published.  
  [His post](https://x.com/eastdakota/status/2128329678633287903).
- **Asked what is affected: "Assume anything that uses RSA or Elliptic Curve cryptography."** Published; still posted; the "RSA" is disputed.  
  [His reply](https://x.com/eastdakota/status/2128333858798186982); [Thomas Ptacek on cryptographers' reaction to "RSA"](https://x.com/tqbf/status/2128348230132101250).
- **Asked "so y'all did crack RSA 2048?": "There are things worse than that."** Deleted by its author.  
  [The deleted post](https://x.com/eastdakota/status/2128334047273480583). The wording is confirmed by [a screenshot Nadim Kobeissi posted](https://x.com/kaepora/status/2128384147601436950) before it disappeared.
- **Anthropic and OpenAI, 5 December: "…separately found weaknesses in some of the cryptography that protects the internet. The weaknesses are in the underlying mathematics and have always existed." And: "…they aren't an immediate threat to the public."** Confirmed, methods withheld.  
  [Anthropic's page](https://www.anthropic.com/news/joint-statement-cryptography); [OpenAI's](https://openai.com/index/joint-statement-recent-advances-cryptography/).
- **New York Times, 7 December: the weakness is in elliptic-curve cryptography.** Reported.  
  Unnamed sources; the labs did not confirm it. Read through [the reporter's own post of the text](https://x.com/dnvolz/status/2130083151565537504).
- **The NSA's own checklist points to the 256-bit curves.** Official, and an inference.  
  [The advisory](https://media.defense.gov/2026/Dec/01/2004039413/-1/-1/0/CSA_Immediate_Actions_Push_Toward_PQC.PDF) (read from the Internet Archive's copy) tells owners to look for "elliptic curves other than P-384 or P-521". Reading that as a warning about the 256-bit curves is [Filippo Valsorda's inference](https://words.filippo.io/nsa-advisory/), not an official statement.
- **Google Chrome intends to stop trusting P-256 certificate-authority keys from 15 March 2027. No reason was given.** Official.  
  [Chrome's announcement](https://blog.google/security/keeping-https-connections-safe-in-chrome/) (3 Dec 2026).
- **The official advice: move to the new locks now.** Official.  
  [Statement by nine technology companies](https://www.anthropic.com/news/joint-statement-post-quantum-cryptography); [NIST's statement of 3 Dec 2026](https://www.nist.gov/pqc/nist-statement-implications-recent-research-cryptographic-security).
- **The reviewers add: use two kinds at once.** Expert review.  
  [The review group](https://cirg.org/statements/1/) encourages "hybrids that combine schemes based on different mathematical foundations".

## Sheet VI. Reading the odds (4:57)

The ranking as a whole is **our reading**. There is no proof for any rung but the last, and experts disagree about several of them.

- **Firmest of the bets: today's hashes and ciphers. Margins shaved, none broken.** Expert consensus.  
  [Anthropic's own AI-assisted cryptanalysis](https://www.anthropic.com/research/discovering-cryptographic-weaknesses) reached 7 of AES-128's 10 rounds; [Fortnow](https://blog.computationalcomplexity.org/2026/12/cryptography-primer.html) on why the autumn's findings almost surely do not touch them.
- **Lattices: intact, and watched. First cracks on paper; one broken cousin.** Our reading.  
  [The review group](https://cirg.org/statements/1/); [UK National Cyber Security Centre](https://www.ncsc.gov.uk/news/ncsc-statement-on-recent-post-quantum-cryptography-research); [NIST](https://www.nist.gov/pqc/nist-statement-implications-recent-research-cryptographic-security). The cousin is HAWK.
- **Codes: unsettled. One design is not yet a standard, and Germany's security agency set the oldest aside this year.** Official.  
  [BSI's note on Classic McEliece](https://www.bsi.bund.de/SharedDocs/Downloads/EN/BSI/Crypto/Notes_Classic_McEliece.pdf?__blob=publicationFile&v=2) (29 Sep 2026): it "should currently no longer be used in new developments".
- **Factoring: holding, for RSA at 3072 bits or more.** Our reading.  
  The [NSA advisory](https://media.defense.gov/2026/Dec/01/2004039413/-1/-1/0/CSA_Immediate_Actions_Push_Toward_PQC.PDF) keeps RSA of 3072 bits as an approved stop-gap.
- **The 256-bit curves: under a cloud. Reported weakened, being retired; browsers have set dates.** Our reading.  
  [Valsorda](https://words.filippo.io/nsa-advisory/); [Mozilla](https://blog.mozilla.org/en/mozilla/post-quantum-transition/), which writes of "a substantial advance in classical cryptanalysis of at least one widely deployed public-key cryptosystem"; [Chrome](https://blog.google/security/keeping-https-connections-safe-in-chrome/).
- **A large quantum computer would end both, whatever else happens.** Published. See Sheet IV.  

## Sheet VII. Money on it (5:44)

- **About 7.2 million of 20.1 million unspent BTC, 36%, sit behind keys that are already on the chain; about 1.7 million of them are the earliest coins.** Published.  
  [Census on Delving Bitcoin](https://delvingbitcoin.org/t/how-much-btc-sits-behind-keys-or-scripts-already-on-chain-block-975-019/3088) (18 Nov 2026, repeated 5 Dec); [Google Quantum AI's whitepaper](https://quantumai.google/static/site-assets/downloads/cryptocurrency-whitepaper.pdf) gives a similar figure by another method.
- **The rest hide behind a hash until they are spent. On Ethereum any account that has ever sent has shown its key; on Solana the address is the key.** Published.  
  [The same whitepaper](https://quantumai.google/static/site-assets/downloads/cryptocurrency-whitepaper.pdf).
- **A broken hash could be repaired by a fork. Stolen coins could not.** Published.  
  [Giechaskiel, Cremers and Rasmussen, "On Bitcoin Security in the Presence of Broken Crypto Primitives"](https://eprint.iacr.org/2016/167).
- **No large chain has changed its locks. QRL has been hash-based since 2018 and Abelian lattice-based since 2022; chains built this way are together worth under 200 million dollars.** Our reading, from published figures.  
  [QRL](https://github.com/theQRL/QRL); [Abelian's whitepaper](https://pqabelian.io/docs/whitepaper.pdf). The total is a sum of market values reported in early December 2026, and prices move.
- **In December, Bitcoin developers proposed signatures built from hashes and passed over lattices.** Published.  
  ["Design for a Bitcoin cryptography upgrade"](https://delvingbitcoin.org/t/design-for-a-bitcoin-cryptography-upgrade/3338) (7 Dec 2026); [the developers' joint statement](https://delvingbitcoin.org/t/joint-statement-on-post-quantum-signature-prioritization/3166) (3 Dec). Nothing is active on Bitcoin.
- **Ethereum's developers plan the same: hash-based signatures on one hash, Keccak-256, with a first step targeted for early 2027.** Published.  
  Ethereum Foundation, [PQAI #1](https://blog.ethereum.org/2026/11/24/pqai-1) and [PQAI #2](https://blog.ethereum.org/2026/12/08/pqai-2). Nothing is live on Ethereum's base layer.

## Sheet VIII. Ground that is not a bet (6:36)

- **In 1949 Claude Shannon showed that a message mixed with a truly random key as long as itself, used once, tells a reader nothing.** Proven.  
  [Shannon, "Communication Theory of Secrecy Systems"](https://doi.org/10.1002/j.1538-7305.1949.tb00928.x).
- **A seal that no amount of computing helps to forge.** Proven.  
  [Wegman and Carter, 1981](https://doi.org/10.1016/0022-0000%2881%2990033-7).
- **A secret split into shares, of which too few reveal nothing.** Proven.  
  [Shamir, "How to Share a Secret", 1979](https://doi.org/10.1145/359168.359176).
- **Counterfoil: an experimental ledger on this ground. Pads, seals, shares, a fixed set of validators.** Published.  
  [This repository](https://github.com/lovon-spec/counterfoil).

## On the poster only

- **RSA-1024 is within reach of a data centre.** Published, as the authors' own estimates.  
  [Weis](https://saweis.net/posts/rsa-896.html) and [Cognition](https://cognition.com/blog/factoring-rsa-260), who puts one such key at about 30 million dollars.
- **P-384 and P-521 are still approved.** Official.  
  [The NSA advisory](https://media.defense.gov/2026/Dec/01/2004039413/-1/-1/0/CSA_Immediate_Actions_Push_Toward_PQC.PDF).
- **WhatsApp is on curves alone.** Published.  
  [WhatsApp's security whitepaper](https://www.whatsapp.com/security/WhatsApp-Security-Whitepaper.pdf) of 30 Oct 2026 has no post-quantum step.
- **Card payments mostly use shared keys.** Published.  
  [EMVCo on quantum computing and chip cards](https://www.emvco.com/knowledge-hub/quantum-computing-and-emv-chip-whats-the-threat/).

## What could not be checked

- The mid-November rumour posts themselves. They are known here only through Alex Thorn's trace.
- Which algorithms the undisclosed findings concern. No lab or agency has said. "Elliptic curves" rests on unnamed press sources, on an inference from the NSA's checklist, and on people who say they were briefed.
- The New York Times article in full. Its text was read through the reporter's own post.
- The NSA's pages directly. They were read from Internet Archive copies made on 5 and 9 December 2026.
- When Scott Aaronson struck out his comment, and why Matthew Prince deleted his reply.
- The certificate shares, which come from a single third-party count.
