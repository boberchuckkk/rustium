# Аудит следующего milestone после v0.1.0

Дата: 2026-12-11. Репозиторий: `G:\Projects\Opencode\rustium`, ветка `main`,
HEAD `a6c4d6c`, синхронизирована с `origin/main`.

Статус: **только аудит**. Ни одна задача из плана не реализована, ни один
публичный API не изменён, новая версия/тег не созданы. Единственный
созданный файл — настоящий отчёт. Решение о реализации принимается
отдельно после ознакомления с этим документом.

## 0. Краткое резюме

v0.1.0 — честно ограниченный технический релиз: конвейер
HTML → DOM → CSS → style → layout → display list → software/GPU paint
работает, есть Boa-рантайм с узким DOM-мостом, GET-only fetcher,
in-memory storage, wasmi-вычисления и зелёный десктопный CI.

Главные остаточные риски для следующего milestone лежат не в «доделке
свойств CSS», а в **границах доверия и manageability**:

1. У страничного JavaScript нет бюджета исполнения: `while (true) {}`
   блокирует поток.
2. CSP читается только из `<meta http-equiv>`, заголовки ответа не
   подключены к политике.
3. Redirect-политика отсутствует: 3xx возвращаются как обычный ответ,
   `Location` не обрабатывается, повторная проверка `FetchPolicy`/CSP
   на каждом хопе не выполняется.
4. Нет публичного механизма отмены fetch; есть только 10-секундный таймаут.
5. Изоляция документов — «один `PageSession` = один `JsRuntime`», но
   origin жёстко задан константой `http://localhost`; политика между
   документами и партиционирование хранилища не определены.
6. `cargo-deny` **не запускается в CI вообще** — ни блокирующим, ни
   advisory-шагом. Документация утверждает обратное.

Отдельно обнаружены расхождения документации (раздел 3): часть из них
завышает проверенность, часть — занижает уже сделанное. Их нужно
устранить **до** начала разработки, иначе milestone начнётся с ложной
точки отсчёта.

## 1. Метод и доказательная база

Изучены без изменения:

- `README.md`, `ROADMAP.md`, `CHANGELOG.md`, `SECURITY.md`,
  `ARCHITECTURE.md`, `docs/next-milestone.md`, `docs/limitations.md`,
  `docs/threat-model.md`, `docs/public-api.md`, `docs/dependencies.md`,
  `docs/css.md`, `docs/js-security.md`, `docs/audit/V0.1.0_AUDIT.md`,
  `docs/audit/V0.1.0_JS_API_AUDIT.md`, `docs/conformance/html5lib-tree.md`,
  `docs/baselines/*.md`, индекс ADR и ADR-0025/0027/0028/0029/0031.
- `Cargo.toml`, `Cargo.lock` (как зафиксированное состояние),
  `.github/workflows/ci.yml`, `.gitattributes`, `rust-toolchain.toml`, `deny.toml`.
- Исходники: `rustium-js/src/lib.rs`, `rustium-webapi/src/lib.rs`,
  `rustium-dom/src/{lib.rs,events.rs}`, `rustium-security/src/lib.rs`,
  `rustium-network/src/lib.rs`, `rustium-shell/src/{lib.rs,session.rs}`,
  `rustium-css/src/lib.rs`, `rustium-style/src/lib.rs`,
  `rustium-layout/src/lib.rs`, diagnostic binary.
- Исходный код `boa_engine` 0.22.0 из локального кэша crates.io:
  `context/mod.rs`, `script.rs`, `vm/mod.rs`, `vm/runtime_limits.rs`,
  `vm/opcode/iteration/loop_ops.rs`, `error/mod.rs`.

В этом аудите **не перезапускались** `cargo test/clippy/fmt/bench` и CI;
использованы зафиксированные доказательства v0.1.0
(`docs/baselines/v0.1.0-ci.md`, `docs/baselines/v0.1.0.md`, CHANGELOG).
Linux/macOS/Android в рамках этого аудита не проверялись. `cargo-deny`
локально не запускался (см. базу `docs/baselines/phase8.md`: инструмент
не установлен). GPU-parity — opt-in и локально 6/6 по записанным
доказательствам, не часть обычного CI.

## 2. Фактическое состояние (короткая таблица)

| Область | Что есть | Что отсутствует / граница |
|---|---|---|
| HTML/DOM | html5ever, tree construction, мутации, event registry с capture/bubble и `prevent_default`/`stop_propagation` на Rust-стороне | 117 известных fails в html5lib-корпусе; 8 `#script-on` skipped |
| CSS | `color`, `background-color`, `font-size`, `margin`/`padding` (1–4 значения), `width`/`height`/`border-width`/`border-color`, `box-sizing`, `gap` (первый токен), `display`, flex/grid подмножество, `grid-*-span` | только `px` и `0`; нет `%`/`em`/`rem`, min/max, `border` shorthand, per-side borders, overflow, positioning, flex grow/shrink/basis/wrap, named grid lines/areas/dense |
| Layout | block/inline, flex row/column, justify/align, equal-column grid + span, gap, box-model подмножество, hit map | нет scrolling/clipping, floats, positioning, инкрементального reflow |
| Paint | software raster + wgpu compute, byte-identical parity 6/6 (локально) | DPR=1, нет damage tracking; GPU tests `#[ignore]` |
| JS | Boa 0.22 interpreter, изолированные realm на `JsRuntime`, job queue, engine-neutral `Value`/`JsError`, безопасные `from_copy_closure` | **нет бюджета/прерывания**, нет JIT, нет claim test262 |
| Web APIs | `getElementById`, `querySelector(All)`, `createElement`, `body`, `title`, `textContent`, `id`, `className`, `tagName`, `value`, `checked`, `get/setAttribute`, `appendChild`, `addEventListener`, `click`, `setValue`, `window.document` | нет `classList`, `children`, `NodeList`, `insertBefore`, `remove`, `style`/CSSOM, timers, `Event`-объекта со скриптовыми методами, `fetch` из скрипта |
| Network | GET-only, `FetchPolicy` перед сокетом, 10 s timeout, in-memory cache/cookie, rustls | **нет redirect**, нет cancel handle, заголовки CSP не подключены |
| Security | общий `Origin`, fail-closed CSP-подмножество, `unsafe_code = "forbid"`, privacy-тесты | нет process sandbox / isolated worlds; CSP meta-only; origin документа фиксирован |
| WASM | wasmi 2.0.5, fuel, без WASI/host imports, без JS-глобала | нет JS `WebAssembly`, нет JIT (решение ADR-0029) |
| CI | десктопный matrix fmt/clippy/build/test/fuzz, green `48621911266` | **нет cargo-deny шага**; Android не поддерживается |

## 3. Расхождения документации — исправить до начала работ

| # | Где | Утверждение | Факт | Приоритет |
|---|---|---|---|---|
| D1 | `docs/limitations.md`, «Security / platform» | «Linux/macOS CI jobs are defined but no remote green result is recorded» | `README.md` и `docs/baselines/v0.1.0-ci.md` фиксируют успешный run `48621911266` на windows/ubuntu/macos. Утверждение устарело и занижает реально проверенное состояние. | Высокий |
| D2 | `SECURITY.md` §5 | «CI security tooling (`cargo-deny`) is currently advisory (`continue-on-error`)» | В `.github/workflows/ci.yml` **нет ни одного** cargo-deny шага, ни advisory, ни blocking. Не подтверждено даже «advisory». | Высокий |
| D3 | `docs/dependencies.md` | «`cargo-deny` enforces license and source policy in CI» | То же: шага нет; проверка лицензий/spirit manually не автоматизирована. | Высокий |
| D4 | `ROADMAP.md`, Phase 0 «Established» | «Android target check, cargo-deny (licenses/sources)» в базовом списке | В текущем CI нет ни Android target check, ни cargo-deny. Историческое утверждение нужно пометить как невыполненное либо явно снять. | Средний |
| D5 | `docs/next-milestone.md`, п. 1 | «Verify CI on all desktop platforms … and record green runs» | Уже выполнено: `docs/baselines/v0.1.0-ci.md`. Осталась только часть про cargo-deny, причём она сформулирована как «wire after fixing gaps», тогда как шага нет вообще. | Средний |
| D6 | `docs/next-milestone.md`, п. 8 | «measured wasmtime-vs-wasmi spike for a JIT path» | ADR-0026 и ADR-0028 помечены `Superseded by ADR-0029`; принят wasmi interpreter без JIT. JIT-путь сегодня не одобрен; формулировка п. 8 устарела. | Средний |
| D7 | `docs/threat-model.md`, заголовок/дата | «Phase 8 review», 2026-11-18; residual risks перечисляют состояние до v0.1.0 | После этой даты сделаны stage 5–8 стабилизации, box model (ADR-0031), `document.title`, security-фиксы. Модель нужно пересмотреть под v0.1.0. | Средний |
| D8 | `SECURITY.md` §5 | «Sandbox … is the gate for Phase 8» | Phase 8 и сам релиз v0.1.0 завершены без sandbox. Нужно прямо сказать: sandbox не реализован и перенесён в следующий milestone, а не является « unlocked gate». | Средний |
| D9 | `Cargo.toml`, комментарий к `wgpu` | «MSRV consequence: workspace `rust-version` = 1.87» | Фактический `rust-version = "1.91"` (из-за `boa_engine` 0.22, ADR-0012). Комментарий устарел. | Низкий |
| D10 | `docs/css.md`, заголовок | «Status: Phase 4», хотя таблица содержит строки Phase 9 и v0.1.0 | Статус-строка не обновлялась вместе с таблицей. | Низкий |
| D11 | `docs/conformance/html5lib-tree.md`, «Harness semantics» | «Rustium has no script engine … scripting_enabled = false everywhere» | В v0.1.0 движок есть, но харнесс по-прежнему пропускает `#script-on`. Нужно переформулировать как «корпус запускается с scripting=false; scripted-тесты не покрыты», без ложного вывода об отсутствии движка. | Низкий |
| D12 | `docs/audit/V0.1.0_JS_API_AUDIT.md` | «no timers, fetch from scripts, CSSOM …», плюс gradual addition `document.title` | Соответствует исходникам (`DOCUMENT_METHODS/PROPERTIES`, `ELEMENT_METHODS/PROPERTIES`). Расхождений нет; документ можно использовать как baseline. | — |

D1–D3 — самые опасные: они создают иллюзию либо «CI не проверен», либо
«security tooling включён». Оба вывода мешают планированию.

## 4. Детальные находки

### 4.1. Бюджет исполнения JavaScript и прерывание (Boa 0.22)

Текущий вызов (`crates/rustium-js/src/lib.rs:454`):

```rust
self.context.eval(Source::from_bytes(source.as_bytes()))
```

`Context::default()` используется без настройки лимитов; поиск по
`rustium-js` не нашёл вызовов `runtime_limits*`, `instructions_remaining`
или `NoInstructionsRemain`. Значит, budgeting сегодня **отсутствует**.

Что реально доступно в Boa 0.22 (проверено по исходникам кэша):

- `RuntimeLimits` (`vm/runtime_limits.rs`) с полями: `stack_size`,
  `loop_iteration`, `backtrace_limit`, `recursion`. Defaults:
  `loop_iteration = u64::MAX` (лимит выключен!), `recursion = 512`,
  `stack_size = 1024 * 10`, `backtrace_limit = 50`.
- Публичные `Context::runtime_limits()`, `set_runtime_limits()`,
  `runtime_limits_mut()` (`context/mod.rs:582–594`) и сеттеры
  `set_loop_iteration_limit`, `set_stack_size_limit`, `set_recursion_limit`,
  `set_backtrace_limit`.
- Проверка циклов: байткод эмитирует `IncrementLoopIteration`
  (`bytecompiler/statement/loop.rs`), операция сверяет счётчик с
  `loop_iteration_limit` и возвращает `RuntimeLimitError::LoopIteration`
  (`vm/opcode/iteration/loop_ops.rs`). Рекурсия/стек проверяются в
  `check_runtime_limits()` при вызовах функций/нативных функций.
- `RuntimeLimitError` превращается в `EngineError`, затем в `JsError`
  (`error/mod.rs:850`). `EngineError` — **неперехватываемый из JS** класс
  ошибок. Это хорошо для бюджета (скрипт не может «проглотить» лимит),
  но хост обязан перевести его в `Error::Js`/`JsError`, а не в panic.
- `ContextOptions::instructions_remaining()` и
  `Context::instructions_remaining()` exist only under `#[cfg(feature = "fuzz")]`;
  при исчерпании VM выбрасывает `EngineError::NoInstructionsRemain`
  (`vm/mod.rs`). Это **fuzz-инструмент**, а не готовый production budget:
  включать `fuzz`-feature в релизный бинарник без отдельного ADR нельзя.
- `Script::evaluate_async()` / `evaluate_async_with_budget()` и
  `Context::run_async_with_budget(budget)` — это **кооперативное
  переключение** между кусками VM (каждые N «clock cycles»), а не
  принудительная остановка. Они требуют async-исполнителя.
  `JsRuntime::eval()` сегодня синхронный; `ScriptRuntime::execute()`
  вызывает его, а затем `run_jobs()` (`rustium-webapi/src/lib.rs:763–783`).

Выводы:

- «Просто включить fuzz-feature и получить budget» — неверно: это меняет
  семантику ошибок и не решает вопрос синхронного вызова.
- «Убить поток с таймаутом» — запрещено политикой: потоков нет, а
  принудительная остановка потока в Rust небезопасна и выходит за
  `unsafe_code = "forbid"`/engine-neutral границу.
- «Прервать вместе с process sandbox» — отдельный, более крупный
  milestone; не подменять budgeting.
- Минимальный честный путь: задать конечный `loop_iteration_limit`,
  оставить конечные `recursion`/`stack_size`, явно тестировать coverage
  (циклы, рекурсия, host callbacks, getter/setter, job queue), и — если
  нужен wall-clock предел — добавить async-вариант evaluations с
  кооперативным yield и проверкой дедлайна между кусками. Любая новая
  публичнаяAPI-форма требует compatibility note.

### 4.2. CSP: только meta, без response headers

- `rustium-security::CspPolicy::from_meta()` (`crates/rustium-security/src/lib.rs:218`)
  парсит `<meta http-equiv="Content-Security-Policy">`. Поддерживаются
  `default-src`, `script-src`, `connect-src`, `img-src`; выражения
  `'none'`, `'self'`, `*`, scheme, explicit origin; неизвестные — deny.
- Док-комментарий к `CspPolicy` («Supported directives: default-src,
  script-src, connect-src») не упоминает уже реализованный `img-src` —
  мелкое внутреннее расхождение.
- `rustium_shell::document_csp()` (`crates/rustium-shell/src/lib.rs:125`)
  читает **только** meta; `PageSession::new` (`session.rs:45–49`) использует
  тот же путь и `DomPolicy { block_third_party: false }`.
- `rustium_network::Response` хранит `headers` и умеет `header()`, но в
  конвейере эти заголовки в CSP не попадают: `fetch()` просто возвращает
  `Response` (`crates/rustium-network/src/lib.rs:244–323`).
- `Origin` для `'self'` в shell — константа `http://localhost`
  (`document_origin()`), что честно описано в ADR-0014, но не подходит
  для реальной навигации.

Следствие: заголовок `Content-Security-Policy: script-src 'none'` на
ответе сегодня **не блокирует** инлайн-скрипт. Это P0-дыра именно в том
PEP, который `SECURITY.md` объявляет центральным.

### 4.3. Redirects и URL-политика

- `Request`/`Response` явно документируют: GET-only, «redirects are not
  implemented» (`rustium-network/src/lib.rs:29–65`).
- `fetch()` вызывает `check_url()` один раз **до** сокета, затем
  сохраняет `response.status().as_u16()` как обычное число; `Location`
  нигде не разбирается, повторной проверки `FetchPolicy`/CSP нет.
- 3xx с телом возвращается как обычный успешный `Response`; 3xx без
  `Location` не приводит к `Error::NotImplemented`.
- Значит, политика применяется к **начальному** URL, но не к
  фактической цели редиректа. Это потенциальный обход origin/CSP
  при появлении любого consumer'а, который начнёт следовать редиректам.

Требуется явно определить: лимит хопов, повторный `check_url` +
`FetchPolicy`/`connect-src` на каждом хопе, схема только http/https,
финальный URL в `Response`, отказ при отсутствии `Location`, запрет
передачи cookie/авторизации между origin, fail closed.

### 4.4. Отмена fetch

- Публичного handle/токена отмены нет. Есть `REQUEST_TIMEOUT = 10s`
  и `tokio::time::timeout` только на сам `client.request(...)`
  (`rustium-network/src/lib.rs:26, 279`).
- `collect_body()` собирает тело без отмены;ository `Fetcher::fetch` —
  синхронный фасад над `runtime.block_on()`.
- Таймаут — не отмена: он не даёт вызывающему прекратить ожидание сразу,
  не гарантирует отсутствие фоновой работы и не покрывает corpo целиком
  единым дедлайном.
- Нужен engine-neutral handle (без Boa/tokio типов в публичном API),
  проверка токена перед сокетом и во время чтения тела, тест на
  loopback-сервере: после отмены — ноль дополнительных запросов и
  отсутствие висящих задач.

### 4.5. Изоляция origin между документами

- `PageSession` означает один DOM, один `JsRuntime`, одну realm на
  сессию (`crates/rustium-shell/src/session.rs:19–26`), что хорошая
  основа: разные сессии не разделяют script state.
- Но origin документа всегда `http://localhost`, CSP — из meta,
  `block_third_party: false`. Нет navigation-response → origin,
  нет политик «документ A не может читать DOM документа B»,
  нет партиционирования storage по.origin в конвейере.
- `rustium-js` и `docs/js-security.md` честно говорят: изоляция — realm
  level; isolated worlds и process separation не реализованы.
- Перед объединением нескольких документов в одной сессии нужен ADR:
 единица доверия — origin, PEP — shell, партиционирование storage — по origin,
  cross-origin DOM/script доступ — fail closed.

### 4.6. cargo-deny

- `deny.toml` существует: license allow-list (включая `Unlicense`,
  `MPL-2.0`, `CC0-1.0`), `unknown-registry = "deny"`,
  `unknown-git = "deny"`, `wildcards = "deny"`, `multiple-versions = "warn"`.
- `.github/workflows/ci.yml` содержит только desktop matrix и opt-in
  `gpu-parity`; cargo-deny-шага нет.
- `docs/baselines/v0.1.0-ci.md` это подтверждает; `docs/baselines/phase8.md`
  помечает проверку лицензий как «not verified locally».
- `docs/dependencies.md` оставляет открытым «License expression still
  needs cargo-deny verification in CI» для `wasmi` — это и есть known
  allow-list gap, упомянутый в `docs/next-milestone.md`.
- Требуется блокирующий шаг в CI, зафиксированная версия cargo-deny,
  `cargo deny check licenses sources bans`, и только после зелёного
  прогона — правки текстов SECURITY/dependencies/ROADMAP. Не добавлять
  `continue-on-error` без явного ADR: это снова превратит политику в
  декларацию.

### 4.7. DOM / Web API: что именно отсутствует

Инвентарь снят с `crates/rustium-webapi/src/lib.rs:658–683`:

| Группа | Реализовано | Отсутствует |
|---|---|---|
| Document | `getElementById`, `querySelector`, `querySelectorAll`, `createElement`, `body`, `addEventListener`, `title` | `head`, `frames`, `innerHTML`, `getElementsByName` (тест ожидает ошибку) |
| Element | `getAttribute`, `setAttribute`, `appendChild`, `addEventListener`, `click`, `setValue`; props `textContent`, `id`, `tagName`, `className`, `value`, `checked` | `classList`, `style`, `insertBefore`, `remove`, `replaceChild`, `removeChild`, `children`, `dataset`, namespace-aware attributes |
| Collections | массив из `querySelectorAll` через value bridge | `NodeList` с live/static семантикой, `children` |
| Events | Rust `EventRegistry`: capture/bubble, `stopPropagation`, `preventDefault`, `default_prevented` | Скриптовые слушатели получают **строку типа** (`Value::String(call.type_name)`, `lib.rs:815`), а не `Event`; нет `EventTarget.dispatchEvent`, mouse/keyboard event objects, trusted flag |
| Browser | `window.document` alias | `setTimeout`/`setInterval`, `clearTimeout`, `fetch`, `location`, `history`, storage APIs, `URL`, `Blob`, `FormData` |
| WASM | engine-side `WasmModule` через CLI/API | JS-глобал `WebAssembly` (решение ADR-0029) |

Важно: `appendChild` уже отклоняет циклы, DOM `events.rs` уже умеет
останавливать распространение — новые Web API должны **подключаться**
к существующим PEP, а не дублировать логику в JS-мосте.

### 4.8. CSS / layout: границы подмножества

- `rustium_css::parse_length()` (`lib.rs:343`) принимает только `12px`
  и `0`. Проценты, `em`, `rem`, `calc()` — `None`, свойство игнорируется
  (fail-soft политика парсера).
- `parse_value()` (`lib.rs:361`) знает `margin`/`padding` (1–4_value
  shorthand), `color`-семейство, `width`/`height`/`border-width`/
  `font-size`, `gap` (только первый токен), `grid-column`/`grid-row`
  (`span N`), `display` (block/inline/inline-block/none/flex/grid),
  `box-sizing`. `border: …` не распознаётся как shorthand; per-side
  border properties отсутствуют (есть только uniform `border-width`).
- ADR-0031 явно recommends: без `border` shorthand, без per-side border,
  без min/max, без процентов/относительных единиц; declared height
  может быть меньше контента, overflow не реализован.
- `ComputedStyle` (rustium-style) содержит `flex_direction`,
  `justify_content`, `align_items`, equal-column `grid_template`, `gap`,
  width/height/border/box-sizing. Нет `flex-grow`, `flex-shrink`,
  `flex-basis`, `flex-wrap`, named grid lines/areas/dense, position,
  overflow.
- Layout grid — row-major sparse auto-placement с occupancy grid;
  flex — равные размеры элементов, без grow/shrink/basis/wrap.
- Итог: `docs/next-milestone.md` п. 2 («CSS box model completion») не
  противоречит коду: он описывает именно то, что ADR-0031 отложил.

### 4.9. Conformance и performance

-Vendored WPT tree corpus: 1967 tests, 8 skipped (`#script-on`),
  1959 runnable, 1842 pass (94.0%), 117 fail; regression gate в
  `tests/conformance`. 88/117 связаны с upstream-пробелами html5ever
  (processing-instruction states, новые tag sets). Сокращение числа
  failures зависит от upstream или patch layer — это не «просто починить
  тесты».
- Бенчмарки —machine-specific reference measurements, без целей. В
  `docs/baselines/v0.1.0.md` прямо сказано: профилирование — prerequisite
  любой оптимизации. Новый milestone не должен добавлять «we are faster
  than X» без измерений.

## 5. Реестр рисков

| Риск | Серьёзность | Почему | Что снижает |
|---|---|---|---|
| Infinite loop / resource exhaustion в скрипте | Критическая | Любая hostile страница блокирует процесс | P0-1 |
| Обход CSP через response header / redirect | Критическая | PEP описан в политике, но не подключён к ответу/хопам | P0-2, P0-3 |
| Неконтролируемая отмена/висящий fetch | Высокая | 10 s таймаут не equals cancellation | P0-4 |
| Смешение origin между документами | Высокая | origin = константа; storage/cross-doc политика не определена | P0-5 |
| Ложная уверенность в supply chain | Высокая | cargo-deny отсутствует в CI при утверждении «enforced» | P0-0, P0-6 |
| Несовместимости Web API при добавлении классов/событий | Средняя | Скрипты сегодня получают строку вместо Event; смена типа — breaking change | P1With compatibility notes |
| Регрессия layout/CSS при %/relative units | Средняя | computed vs used value начнут расходиться; golden images могут измениться | P2 + baseline/golden tests |
| Снижение conformance при обновлении html5ever | Средняя | baseline gate может упасть | P3 + явный rerun |
| Преждевременный Android/JIT claim | Средняя | нет бэкенда/решения ADR | P4, запрет claims |

## 6. План milestone: P0–P4

Ниже — **предлагаемые** задачи с измеримыми критериями. Порядок внутри
P0 фиксирован: сначала честная документация, затем безопасность/ресурсы.
Пороги (числа) — отправные значения, уточняются измерением в задаче;
результат фиксируется в `docs/baselines/` и/или ADR.

### P0 — блокирующие: честность, границы доверия,things управление ресурсами

**P0-0. Привести документацию в соответствие с кодом и CI.**
Критерии приёмки:
- устранены D1–D8 и D9–D11 из раздела 3; в `SECURITY.md`,
  `docs/limitations.md`, `docs/dependencies.md`, `ROADMAP.md`,
  `docs/threat-model.md`, `docs/next-milestone.md`, `docs/css.md`,
  `docs/conformance/html5lib-tree.md` нет утверждений, противоречащих
  `.github/workflows/ci.yml` и исходникам;
- в `docs/next-milestone.md` п. 1 отмечен как выполненная проверка CI,
  п. 8 переформулирован без «JIT path» (или прямо сосылается на ADR-0029
  и требует нового ADR для JIT);
- текст «advisory cargo-deny» заменён на фактическое состояние до P0-6;
- ни один документ не называет v0.1.0 «0.2.0» без пометки
  «historical baseline» (исключения — уже существующие архивные baseline-файлы).

**P0-1. Бюджет и прерывание исполнения JS (ADR обязателен).**
Критерии приёмки:
- ADR фиксирует выбор: finite `RuntimeLimits` + handling engine error;
  async-вариант с coop yield — отдельно; fuzz-feature в production
  не включается без отдельного обоснования; thread kill исключён;
- `JsRuntime` задаёт конечный `loop_iteration_limit` (стартовое
  предложение: 1_000_000 итераций) и сохраняет конечные
  `recursion = 512`, `stack_size = 10 * 1024`; значения настраиваются
  из публичного engine-neutral API без утечки Boa-типов;
- интеграционные тесты: `while(true){}`, взаимная рекурсия, глубокий
  host callback, цикл в getter/setter, цикл с `-await`-job queue —
  каждый завершается ≤ 1 с (или ≤ заданному числу инструкций) и даёт
  `Error::Js`, а не panic изк скрипта; тест подтверждает, что скрипт
  не может перехватить бюджет через `try/catch`;
- новый/изменённый публичный API сопровождён compatibility note;
- `unsafe_code = "forbid"` и absence новых зависимостей сохранены;
- nieЯкий process/thread termination не используется.

**P0-2. CSP из response headers + единый PEP.**
Критерии приёмки:
- `CspPolicy` получает парсер для `Content-Security-Policy` заголовка,
  отдельный от `from_meta`, с теми же fail-closed правилами;
- `rustium-network::Response` остаётся engine-neutral; заголовок
  разбирается в shell/навигационном слое и попадает в `DomPolicy`
  и `FetchPolicy`, а не «где-нибудь в network»;
- ADR определяет комбинацию meta+header (например, пересечение
  политик) и поведение при нескольких заголовках; неизвестная
  директива/выражение не расширяет доступ;
- тесты loopback: `script-src 'none'` в header блокирует inline-скрипт;
  `connect-src` блокирует fetch; `img-src` блокирует картинку;
  header + meta комбинируются по ADR; nums вызовов PEP задокументированы;
- обновлены `SECURITY.md`, `docs/threat-model.md`, `docs/js-security.md`;
  без `unsafe` и без обхода границы crate.

**P0-3. Redirect policy и проверка URL на каждом хопе.**
Критерии приёмки:
- реализован явный follow-режим с лимитом (старт: 5 хопов), только
  http/https; `Response.final_url` ≠ исходному URL после редиректа;
- на каждом хопе заново вызываются `FetchPolicy`/`check_url` и CSP
  `connect-src`; при отказе — ноль дополнительных сокетов в loopback
  счётчике;
- 3xx без `Location`, циклический redirect, превышение лимита —
  `Error::NotImplemented`/описательная ошибка, не бесконечный цикл;
- cookie/Authorization не утекают на другой origin (тест с двумя
  loopback-портами как разными origin);
- docs/limitations и threat-model обновлены; где поведение отличается
  от браузера — явно описано.

**P0-4. Публичная отмена fetch.**
Критерии приёмки:
- engine-neutral handle/токен (например, `FetchHandle` / `CancellationToken`
  в `rustium-core`/`rustium-network`) доступен вызывающему без
  boa/tokio/hyper типов в сигнатуре;
- отмена до сокета и во время чтения тела возвращает описательную
  ошибку; loopback-тест доказывает ноль запросов после отмены и
  отсутствие висящих фоновых задач;
- существующий 10 s timeout не снят; compatibility note для
  `Fetcher::fetch`/`fetch_url` (добавление аргумента — либо новый метод,
  либо документированное изменение);
- privacy-тесты из phase8 остаются зелёными.

**P0-5. Модель origin для нескольких документов + изоляция storage.**
Критерии приёмки:
- ADR описывает владельца origin (shell), передачу origin из навигации
  в `PageSession`/`DomPolicy`, правила cross-origin DOM/script access
  и partition key для cache/cookie;
- два `PageSession` с разными origin не разделяют `JsRuntime`, DOM
  или storage; тест подтверждает отказ в cross-origin доступе и
  отсутствие утечки cookie;
- константа `document_origin()` остаётся только в диагностическом
  пути local-file и явно помечена как таковая;
- fail closed: неизвестные origin/scheme не получают доступ по умолчанию.

**P0-6. Блокирующий cargo-deny в CI.**
Критерии приёмки:
- в `.github/workflows/ci.yml` добавлен отдельный job с зафиксированной
  версией cargo-deny и командой `cargo deny check licenses sources bans`;
  job блокирующий, без `continue-on-error`;
- `cargo deny check …` проходит локально и в CI на всех трёх ОС;
- `wasmi` license expression явно проверен и, если нужно, добавлен в
  allow-list с обоснованием в `docs/dependencies.md`;
- `SECURITY.md` §5/§6, `docs/dependencies.md`, `ROADMAP.md` и
  `docs/baselines/phase8.md` обновлены под фактический blocking-режим;
- ни один dependency не добавлен без ADR/записи в `docs/dependencies.md`.

### P1 — Web API и DOM (после P0, чтобы не закреплять unsafe-поведение)

**P1-1. Таймеры `setTimeout`/`setInterval` + отмена.**
Критерии: детерминированный виртуальный clock в тестах; `clearTimeout`/
`clearInterval`; таймеры не работают после закрытия страницы; job queue
прокручивается через существующий `run_jobs()`; нет нативных потоков;
compatibility note и тесты на порядок/вложенность колбэков.

**P1-2. DOM: `classList`, `children`, `NodeList`, `insertBefore`, `remove`.**
Критерии: каждый API покрыт юнит-тестом; `classList` =
`add/remove/toggle/contains`; `insertBefore` отклоняет циклы и
 собственный parent по правилам DOM; `remove` работает на detached node;
явно документировано, `NodeList` live или static; `children` — только
элементы; opaque `NodeId` не утекают за bridge.

**P1-3. Скриптовый `Event` с `preventDefault`/`stopPropagation`.**
Критерии: вместо строки передаётся engine-neutral event object;
методы реально влияют на `EventRegistry::dispatch` и результат click;
capture/bubble из скрипта соответствуют Rust-реализации; добавлен
compatibility note (смена аргумента callback — breaking change);
тесты на `defaultPrevented` и остановку распространения; trusted flag либо
реализован честно, либо явно absent.

**P1-4. `style`/CSSOM-мост.**
Критерии: `element.style.*` читает/пишет inline declarations, попадающие
в `rustium_style::recalc`; неподдерживаемые свойства fail closed и не
создают видимость успеха; нет произвольного CSS-текста из строки без
парсера; тесты на каскад inline vs author stylesheet.

### P2 — CSS/layout (с golden/baseline evidence)

**P2-1. Проценты и относительные единицы + min/max size.**
Критерии: `%` разрешается относительно containing block, `em`/`rem`
относительно font-size, `min-*`/`max-*` клампируют used value;
`docs/css.md` обновляет графу computed/used; тесты + WPT-evidence
для каждой введённой возможности; golden images пересняты легально
(с объяснением изменений); performance baseline не ухудшается без
профиля.

**P2-2. `overflow` + clipping/scrolling модель.**
Критерии: `hidden|auto|scroll` реально клиппуют display list; hit map
учитывает scroll offset; скролл не ломает GPU/software parity (6/6);
где scrolling только частичный — прямо в `docs/limitations.md`.

**P2-3. Flex grow/shrink/basis/wrap.**
Критерии: все четыре свойства влияют на layout предсказуемо; teсты с
разными flex-basis/shrink и wrap; documented interaction с justify/align;
без «почти как в браузере» формулировок.

**P2-4. Grid: named lines/areas/dense packing.**
Критерии: тесты на named lines, `grid-template-areas`, dense packing;
старый sparse auto-placement не регрессирует; baseline обновлён.

**P2-5. Позиционирование (relative/absolute).**
Критерии: containing block и stacking order определены в ADR/тестах;
взаимодействие с overflow из P2-2 покрыто; floats остаются вне scope
и явно перечислены как limitation.

### P3 — Conformance и качество доказательств

**P3-1. Сокращение 117 html5lib failures.**
Критерии: корпус реально перезапущен (`cargo test -p rustium-conformance`);
новый счёт прохождений записан в `docs/conformance/html5lib-tree.md`
с датой и версией; baseline в `tests/conformance/src/baseline.rs` поднят
только после зелёного прогона; 8 `#script-on` остаются явно skipped;
upstream-неисправимые расхождения описаны, а не скопированы как «fixed».

**P3-2. WPT-доказательства для новых CSS/DOM возможностей.**
Критерии: для каждой возможности из P1/P2 есть либо WPT-кейс с
результатом, либо локальный тест с описанием, почему WPT неприменим;
никакого заявления «совместимо со стандартом» без запущенного набора.

### P4 — Платформа, производительность, расширения

**P4-1. Android backend.**
Критерии: windowing/surface/storage paths реализованы; реальный device
или emulator test записан в `docs/baselines/`; до этого README и
limitations продолжают говорить «Android not supported». Не добавлять
Android в CI matrix ради галочки.

**P4-2. Профилирование до оптимизаций.**
Критерии: профили DOM/style/layout сохранены как артефакты с командой
воспроизведения; любая оптимизация имеет до/после в same-run сравнении;
без профиля изменения производительности не принимаются.

**P4-3. Расширения и JS WebAssembly API.**
Критерии: ADR-0025 переведён из `Proposed` в принятое/отклонённое решение
до реализации; текущий runtime — wasmi по ADR-0029, без WASI и JIT;
если предлагается JIT — новый spike + ADR с сравнением и оценкой
`unsafe`-границы; `unsafe_code = "forbid"` не ослабляется.

## 7. Ограничения и не-цели этого milestone

- Не переписывать движок и не «упрощать»arkitecture ради скорости.
- Не добавлять placeholder API: каждый метод — с поведением и тестом.
- Не добавлять зависимости без обоснования в ADR/`docs/dependencies.md`.
- Не оптимизировать без профиля (P4-2).
- Не заявлять совместимость со стандартами без запущенных тестов.
- Не менять публичные API без compatibility note; breaking changes P1-3
  оформляются отдельно.
- Не создавать release/version tag в рамках этого milestone.
- Не подменять budgeting «просто убей поток» или process sandbox; не
  заявлять sandbox, пока он не реализован.
- Сохранять independence: только собственная Rust-реализация, без
  копирования исходников Chromium/WebKit/Servo и без обёрток над ними.
- Сохранять privacy-инварианты SECURITY.md §1 и `unsafe_code = "forbid"`.

## 8. Заключение

Проект готов к milestone «браузерная совместимость и security hardening»,
но **не готов начинать его с кода**: сначала нужно привести в порядок
документацию (P0-0), затем закрыть критические PEP-проблемы
(бюджет JS, CSP-заголовки, redirect-политика, origin/cancel). Работы P1–P4
имеют смысл только после того, как P0 зафиксирован тестами и ADR.

Все критерии приёмки выше сформулированы так, чтобы их можно было
проверить командой/тестом/АДР; где приведены числа — это стартовые
предложения, требующие подтверждения измерением в самой задаче.

Настоящий отчёт **не** является разрешением на реализацию. Дальнейшие
изменения — только после явного одобрения плана пользователем.
