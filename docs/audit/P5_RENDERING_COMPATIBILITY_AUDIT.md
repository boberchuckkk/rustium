# P5 — Rendering & Browser Compatibility: аудит и план

Дата: 2026-12-14. Репозиторий: `G:\Projects\Opencode\rustium`, `main`
`cae2b40`, синхронизирован с `origin/main`.

**Статус: только аудит и планирование.** Движок, публичные API, ADR
реализации и версия не изменялись. Создан только этот документ. Оценки
ниже проверены по текущим исходникам, тестам, ADR, бенчмаркам и CI;
предыдущие аудиты использованы только как указатели, не как доказательство.

## 0. Метод и границы доверия

Проверено напрямую:

- `Cargo.toml`, все манифесты кратов, `Cargo.lock`, `.github/workflows/ci.yml`,
  `rust-toolchain.toml`, `deny.toml`.
- Исходники `rustium-layout`, `rustium-text`, `rustium-renderer`,
  `rustium-css`, `rustium-style`, `rustium-dom`, `rustium-html`,
  `rustium-image`, `rustium-shell`, `rustium-security`, `rustium-webapi`,
  `tests/conformance`, `benches/rustium-bench`.
- ADR 0000–0046, `docs/baselines/*.md`, `docs/conformance/*.md`,
  `docs/limitations.md`, `docs/public-api.md`, `ARCHITECTURE.md`.
- Собственные прогоны: `cargo test --workspace -j 1`, clippy/fmt,
  `cargo deny`, fuzz, Criterion-бенчмарки, а также изолированные
  A/B-эксперименты в копиях дерева вне репозитория
  (`H:\Temp\opencode\rustium-v010`, `H:\Temp\opencode\rustium-p5-profile`,
  отдельный `CARGO_TARGET_DIR`). Рабочий репозиторий в этих опытах не
  менялся.

Не проверено и не заявляется: удалённый CI после последнего пуша,
GPU-parity на этом аудите (тесты `#[ignore]`), Android, WPT-наборы,
которых в репозитории нет.

## 1. Текущая оценка реализации

### 1.1 Что реально есть

| Подсистема | Проверенный факт |
|---|---|
| Layout | block/inline, flex (row; grow/shrink/basis/wrap), grid (equal columns, `span N`, named areas, dense flow), box model, overflow clipping, relative positioning; `DisplayList { size, items, hits }` |
| CSS | `px`/`%`/`em`/`rem`, min/max size, casing/cascade subset, inline `style`, `position: static|relative|absolute` (absolute parses but behaves as static) |
| Рендер | software `Raster` + wgpu compute compositor, byte-parity 6/6 в записи v0.1.0 (опт-ин, `#[ignore]`); `DisplayItem` = `Rect`/`Text`/`Image` |
| Текст | один встроенный Go Regular, `ab_glyph` outline/coverage, `measure()` = сумма `advance()`, `__bidi` groundwork, greedy ASCII word wrap в layout |
| Hit testing | `HitMap` строится из display items **после** overflow-clip post-pass; `metrics()`/`measure()` согласованы с pen-advance рендеров |
| Конформанс | 58 вендоренных html5lib `.dat`, 1842/117/8 (прогон 2026-12-14), CSS corpora hand-authored 48/48 и 26/26; WPT CSS/DOM нет |
| CI | desktop matrix fmt/clippy/build/test/fuzz, blocking cargo-deny 0.22.3, GPU-parity opt-in (`workflow_dispatch`) |

### 1.2 Верифицированные остаточные ограничения

- Позиционирование: нет containing-block resolution для absolute, нет
  auto margins для absolutely positioned boxes, нет stacking context/z-index,
  нет `position: fixed|sticky`.
- Scroll: нет scroll container, scroll offset, scrollable overflow area,
  scroll propagation, wheel/pointer интеграции. `overflow: auto|scroll`
  только клиппирует.
- SVG: в DOM есть `Namespace::Svg` и HTML5 foreign-content парсинг, но
  нет SVG DOM-классов, path-data, fill/stroke, transform, viewBox, SVG-in-img.
- Текст: нет font discovery/fallback, shaping/kerning/ligatures, сложных
  скриптов, полного UAX#9 и UAX#14, `line-height`, `vertical-align`.
- Конформанс: infra-ошибки смешаны с `failed`, категории `unsupported`
  нет, `--toolchain` в CI не закреплён (только `stable`), GPU-parity не
  в обычном CI.
- Архитектура: `RUSTIUM_GPU_TESTS` в CI — мёртвый флаг (в коде не
  читается), `rustium-image`/`rustium-wasm` не покрыты lockstep-тестом,
  направление зависимостей проверяется только ревью.

## 2. Layout regression: root-cause analysis (P0)

### 2.1 Воспроизведение

Одинаковая команда на трёх деревьях, отдельные `CARGO_TARGET_DIR`
и отдельные target-директории для изолированных копий:

```
cargo bench -p rustium-bench --bench cpu --no-run
<cpu-exe> --bench --sample-size 10 --warm-up-time 1 --measurement-time 2 \
  cpu/layout/100_blocks
```

| Дерево | Медиана `cpu/layout/100_blocks` |
|---|---:|
| `v0.1.0` (тег, без P0–P4) | 1.6477 ms |
| `HEAD cae2b40` (текущий) | 1.6715 ms |
| `HEAD`, experimentalно отключён `apply_overflow_clips()` | 1.6699 ms |

Инструментированный вызов `apply_overflow_clips()` в копии `HEAD`:
27.8–65.9 µs на прогон при 500 display items, т.е. ~2–4% от 1.67 ms.
Разница между включённым и выключенным проходом — в пределах шума.

### 2.2 Root cause

1. **Overflow post-pass не является причиной.** гипотеза в
   `docs/baselines/p4.md` ("likely related to the overflow content-box pass")
   опровергнута A/B-измерением: 1.6715 ms против 1.6699 ms; стоимость
   proхода ~27–66 µs.
2. **Регресс существовал уже в v0.1.0.** тот же тег даёт 1.6477 ms.
   Следовательно, "43%" из p4.md — не дельта P2, а сравнение Criterion
   с его внутренним `base`, накопленным в `target/criterion`, а не с
   чистой предыдущей версией. В `base/estimates.json` и
   `new/estimates.json` время совпадает (~1.6619 ms медиана), то есть
   сохранённый `base` был перезаписан текущим прогоном; исходный `%`
   относится к более раннему состоянию движка.
3. **Исторический источник 10× роста** зафиксирован в
   `docs/baselines/phase4.md`: `cpu/layout/100_blocks` вырос с ~159 µs
   (Phase 1, bitmap font) до ~1.62 ms после перехода на настоящие
   метрики шрифта. Это ожидаемое некоторые изменение, а не баг P2.
4. **Фактический hotspot сегодня** — `rustium-text::measure()`:
   на каждый символ вызывается `advance()` → `font()` (`OnceLock`),
   `is_covered()`, `glyph_id()`, `font.scaled(size).h_advance(id)`;
   `metrics()` отдельно вызывает `font()`+`scaled()` на каждый word token
   и ещё раз на strut. При 100 блоках это сотни вызовов на кадр.
   Алгоритмический порядок остаётся O(символов), но константа высокая
   из-за повторного получения шрифта/масштаба и отсутствия кэша
   кэш результатов отсутствует (в software-пути).

### 2.3 Почему это не "unexplained regression" больше

Причина известна и документируется: переход с bitmap-math на реальные
font metrics (Phase 4) +_methodology Criterion internal baseline. P2-изменения
не объясняют 43%. Любая будущая оптимизация должна измеряться относительно
чистого `v0.1.0`/`HEAD` A/B в одинаковых настройках, а не относительно внутреннего baseline Criterion.

### 2.4 План устранения (только после одобрения)

| Поле | Значение |
|---|---|
| Затронутые краты | `rustium-text` (горячий path), `rustium-layout` (вызовы) |
| Технический scope | Измерить `measure`/`advance`/`metrics` в изоляции; затем, **если профиль подтвердит**, кэшировать `scaled` и advance по `(char, font_size)` или перевести `measure()` на один `scaled` на run; не трогать GPU-atlas |
| Зависимости | Нет новых зависимостей; требуется ADR на изменение контракта measure/advance, если оно станет видимым |
| Тесты | Существующие golden/parity и `font::tests::*` обязаны остаться зелёными; добавить тест согласованности measure/pen-advance |
| Acceptance | Criterion A/B на одинаковом железе и настройках;Doc с абсолютными median до/после; zero correctness regression; только hot path |
| Ожидаемый perf impact | Гипотеза: снижение константы measure; численной цели не ставим до профиля |
| Документация | `docs/baselines/phase1.md`/`phase4.md`/`p4.md` — уточнить methodology; nuevo baseline в `docs/baselines/p5-perf.md` |

## 3. CSS Positioning architecture (P1)

### 3.1 Текущее состояние (проверено)

- `rustium-css`: `position: static|relative|absolute` и `top/right/bottom/left`
  как length (parse_value).
- `rustium-style`: `enum Position`, `ComputedStyle { position, inset: Spacing }`,
  разрешение инсетов против containing width/height.
- `rustium-layout`: `position: relative` сдвигает `x/y` в `layout_block` и в
  replaced-element path; поток не меняется.
- `absolute` парсится, но в layout обрабатывается как static.

### 3.2 Архитектура для полного позиционирования

```
ComputedStyle          Layout (containing block)        DisplayList            Renderer/HitMap
position + inset  -->  resolve CB (for absolute)  -->  items + clip rects --> paint order
                       relative shift (done)             stacking key        hit-test в том же
                       absolute out-of-flow              (new field)         порядке
```

Решения, которые нужны в ADR:

1. **Containing block** — для `absolute`: ближайший ancestor с
   `position != static`, иначе initial containing block = viewport.
   Требуется карта node → containing rect (аналог `content_rects`),
   доступная до того, как абсолютный child laying out.
2. **Инсеты** — `left+right` и `top+bottom` вместе с auto width/height;
   `auto` margins решаются по CSS 2.1 §10.3.7, но только для
   реализованного подмножества; unsupported combinations fail closed
   и документируются.
3. **Stacking** — `z-index` **не** вводить в этом milestone; определить
   детерминированный painting order: positioned descendants после
   in-flow, в document order. Ключ сортировки должен быть в
   `DisplayList`, а не в renderer, чтобы software/GPU остались
   byte-identical.
4. **Overflow** — абсолютно позиционированный потомок clip-ится
   content box предка с `overflow != visible` только если этот предок
   является его containing block (иначе — по factored clip chain).
5. **Hit testing** — `HitMap` строится из того же упорядоченного списка;
   тесты на перекрытие positioned и static элементов.
6. **fixed/sticky** — отдельная оценка: нужен viewport-anchored CB,
   scroll state, lifecycle и взаимодействие с transform; **не**
   реализовывать в P5.

### 3.3 План задачи P5-CSS-POSITIONING

| Поле | Значение |
|---|---|
| Затронутые краты | `rustium-css`, `rustium-style`, `rustium-layout`, `rustium-renderer`, `tests/integration` |
| Scope | absolute CB, insets, auto margins subset, painting order field, overflow interaction, hit map order, parser tests |
| Зависимости | ADR (новый), решений по z-index/fixed/sticky — нет |
| Тесты | style resolve tests; layout geometry tests; golden render; GPU parity; hit test на перекрытие; regression на relative |
| Acceptance | absolute box placement matches documented CB rules; software==GPU byte-identical; hit map respects paint order; `position: fixed|sticky` остаются unsupported без fake success |
| Perf impact | Дополнительный pass по дереву для CB; ожидается <2% layout, измерить Criterion |
| Docs | `docs/css.md`, `docs/limitations.md`, новый ADR, `docs/public-api.md` |

## 4. Scrolling architecture (P1)

### 4.1 Текущее состояние (проверено)

`DisplayList` не имеет scroll state; `overflow: auto|scroll` обрабатывается
одинаково с `hidden` через `apply_overflow_clips()`. `HitMap` строится
из уже клипнутых items. Никаких scroll offset API, wheel input, pointer
delta в `PageSession`/`window` нет.

### 4.2 Предлагаемая архитектура (backend-neutral)

```
StyleTree (overflow)  ->  Layout: ScrollContainer { id, client_rect,
                             scroll_rect, offset: (f32,f32) }
                             DisplayList { items, hits, scroll: Vec<..> }
                                     |
                  +------------------+------------------+
                  |                                     |
             Software Raster                      GPU compute
        (apply translate + clip)            (same transform in WGSL)
                  |                                     |
          HitMap with inverse scroll offset  (shared geometry step)
```

Ключевые инварианты:

- scroll — свойство **display list / geometry**, не GPU-бэкенда; оба
  рендера применяют одну и ту же translate+clip формулу.
- `scroll_rect` = union не-clipped children geometry; client rect =
  content box контейнера.
- Hit test: обратный перевод точки на `offset` перед проверкой rect.
- Вложенные контейнеры: offset композируется по цепочке предков;
  clipping применяется на каждом уровне.
- Scroll propagation и wheel input — отдельный слой (`PageSession`),
  не layout.
- Positioned elements: CB абсолютного потомка может быть scroll
  container; минимальная версия — absolute внутри scroll container
  прокручивается вместе с содержимым.

### 4.3 План задачи P5-SCROLL

| Поле | Значение |
|---|---|
| Краты | `rustium-style`, `rustium-layout`, `rustium-renderer` (software + GPU), `rustium-shell`, `tests/integration` |
| Scope | scroll state в DisplayList; translate+clip; hit offset; nested chain; wheel/pointer в session; regression suite |
| Зависимости | ADR; завершённая архитектура absolute positioning из §3 |
| Тесты | nested scrolling geometry; clip correctness; hit test after scroll; byte-parity после scroll; wheel integration |
| Acceptance | вложенные контейнеры работают; клип сохраняется; hit respects offset; software/GPU совпадают; golden tests не регрессируют |
| Perf impact | +один pass по items и scroll map; измерить Criterion; цель — <5% layout |
| Docs | `docs/css.md`, `docs/limitations.md`, `docs/public-api.md`, ADR |

## 5. SVG architecture proposal (P2)

### 5.1 Проверенные факты

- XML-парсера нет; SVG имена разбираются как HTML5 foreign content
  через `html5ever`; `Namespace::Svg` и префиксы сохраняются в DOM.
- Ниже parser/DOM namespace **не используется**: style/layout/render
  обрабатывают SVG-элементы как обычные block/inline.
- `<style>` внутри SVG не собирается (`stylesheets_from_document`
  фильтрует `Namespace::Html`).
- `DisplayItem` не имеет векторных примитивов; `<img>` резолвится
  только через `decode_png`.
- path/fill/stroke/transform/viewBox отсутствуют.

### 5.2 Proposal

Выделить `rustium-svg` **только с отдельным ADR**, как leaf-крат:

1. **Парсинг** — переиспользовать уже имеющийся HTML5 foreign content
   sink; отдельный XML dependency не вводить до сравнения альтернатив.
2. **DOM** — если нужны SVG-специфичные типы, добавить их в
   `rustium-dom` как данные, не как новыйircular dependency.
3. **Geometry** — path-data parser, basic shapes, fill/stroke,
   transform matrix, viewBox mapping в `rustium-svg`; результат —
  	new variant `DisplayItem::Vector` (или отдельный VectorList),
   контракт с layout/renderer фиксируется ADR.
4. **SVG-in-img** — отдельный, более простой этап: безопасный SVG
   rasterizer как leaf, мимо `rustium-image` (PNG-only), но через
   тот же `ImageResolver`, CSP `img-src` и path containment.
5. **External libs** (`resvg`/`usvg`) — не добавлять без ADR, проверки
   license/MSRV/network/telemetry и сравнения с owned-подходом;
   допустимы разве что как изолированный leaf для `<img src=".svg">`.
6. **Security** — SVG не должен исполнять скрипты, грузить внешние
   ссылки или обходить CSP; кириллица/Unicode в тексте SVG — через
   общий text pipeline.

### 5.3 План задачи P5-SVG (проектирование)

| Поле | Значение |
|---|---|
| Краты | новый `rustium-svg` (после ADR), `rustium-dom`, `rustium-layout`, `rustium-renderer`, `rustium-shell` |
| Scope | XML strategy, SVG DOM, path/shapes, fill/stroke, transforms, viewBox, SVG-in-img, security PEP |
| Зависимости | ADR, сравнение resvg/usvg vs own parser, dependency review |
| Тесты | parser unit tests; golden vector render; CSP/network tests; namespace regression |
| Acceptance | ADR принят до кода; ни одной новой workspace-зависимости без обоснования; SVG-тесты детерминированы; software/GPU parity |
| Perf impact | новый pass только для SVG-поддеревьев; измерить отдельным бенчмарком |
| Docs | `docs/limitations.md`, `docs/dependencies.md`, `docs/public-api.md`, ADR, `docs/architecture` |

## 6. Text rendering assessment (P2)

Проверено (`rustium-text`, `font.rs`, `bidi.rs`, `layout/lib.rs`, `renderer/*`):

- один встроенный шрифт (`include_bytes!`, `OnceLock`), `Font::from_bytes`
  как единственный extension point; системного discovery/fallback нет.
- `measure()` = сумма `advance()`; `advance()` = h_advance через
  `ab_glyph`; kerning/shaping/ligatures отсутствуют.
- Покрытие: Latin/Greek/Cyrillic; CJK/Hebrew/Arabic дают advance 0 и
  не rasterize; синтеза нет.
- Bidi: `BidiClass {L,R,Neutral}`, per-word reversal; embedding levels,
  paragraph direction, paired brackets, Arabic joining — нет.
- Line breaking: greedy ASCII whitespace в **layout**, не в text;
  UAX#14/hyphenation/CJK break — нет.
- Метрики: `LineMetrics {ascent, descent, line_gap}`, `sane_size`
  клампит нефинитные значения.
- Согласованность: layout, software pen и GPU pen используют ту же
  `advance()`; `DisplayItem::Text` содержит уже визуально
    переупорядоченный текст. Исключение: approximate width при
    overflow clipping (`chars().count()*font_size*0.6`), явноocumented.
- Извлечение в standalone text-engine потребует: зафиксировать API
  (`Font`, `LineMetrics`, `measure`, `advance`, `rasterize`, bidi),
  решить судьбу неиспользуемой зависимости `rustium-core`, перенести
  line-breaking/bidi в text или зафиксировать контракт снаружи,
  сохранить измерение==paint advance и golden/parity baselines.

**Рекомендация:** сначала оптимизировать и стабилизировать текущий API
(см. §2), затем рассматривать извлечение; замену движка без миграции
и бенчмарков не делать. Шейпинг — отдельный ADR при появлении
complex-script контента.

## 7. WPT/CSS/DOM conformance strategy (P3)

Проверено:

- html5lib tree corpus: 1967 cases, 8 `#script-on` skipped, 1842 pass /
  117 fail в записи и в rerun 2026-12-14; per-file baseline gate.
- CSS corpora вручную сгенерированы (48 selector, 26 cascade); WPT
  CSS/DOM corpora **не вендорены**.
- `FileResult` имеет только `passed/failed/skipped`; infra errors
  различаются строкой diagnostics, но попадают в `failed`;
  отдельной категории `unsupported` нет.
- CI toolchain pin — только `stable`, без версии.

План:

1. Добавитьmachine-readable report (`json`) с категориями
   `pass/fail/unsupported/skip/infra` и reason code (`upstream`,
   `rustium-bug`, `missing-feature`, `harness`).
2. Вендорировать узкий WPT CSS/DOM subset с фиксированным upstream
   commit и лицензией; явно документировать filter policy.
3. Вернуть `scripted_*.dat` после того, как scripting готов к ним
   (сейчас 8 skipped).
4. Разделить error-code conformance от tree dump.
5. Зафиксировать версию toolchain в CI (или явно документировать
   "stable only" как>"risk accepted").
6. Golden/baseline gate для CSS/layout P1–P2 и opt-in GPU parity
   включить в доказательную базу для каждой задачи.

## 8. Standalone crate extraction candidates

Оценка по текущим манифестам и public API:

| Кандидат | API stability | Зависимости | Coupling | Difficulty | Use case |
|---|---|---|---|---|---|
| `rustium-image` | `ImageData`, `decode_png`, limits | `png`, `core::Error` | минимальный | низкая | PNG decoder library |
| `rustium-text` | `Font`, metrics, `measure`, bidi | `ab_glyph`, TTF asset | layout/renderer contract | низкая/средняя | text metrics/raster lib |
| `rustium-css` | parser, `Value`, selectors | `core` | style-specific selector model | средняя | CSS value/selector parser |
| `rustium-dom` | arena `Tree`, `NodeId`, events | `core` | engine event model | средняя | DOM-like arena library |
| `rustium-html` | parse_document/fragment | html5ever, dom, css | concrete sink/output | средняя/высокая | generic html5ever→sink wrapper |
| `rustium-renderer` | Raster, GPU | layout/text/platform, wgpu | DisplayList contract | высокая | raster/GPU backend libs |
| `rustium-layout` | layout*, DisplayList, HitMap | dom/style/text/image | DisplayItem holds ImageData | высокая | layout engine (после выноса geometry crate) |

**Вывод:** извлечение оправдано только после стабилизации API и
появления реального внешнего потребителя; сейчас приоритет —
внутренние контракты и ADR, не split. Побочные исправления (без
извлечения): добавить image/wasm в lockstep-тест, убрать мёртвый
`RUSTIUM_GPU_TESTS` или реально его читать.

## 9. Prioritized roadmap P5

| Приоритет | Задача | Предпосылки |
|---|---|---|
| P5-0 | Подтвердить/root-cause layout regression, зафиксировать methodology | этот аудит |
| P5-1 | Absolute positioning + CB + stacking order + hit test | P5-0 не обязателен, но ADR обязателен |
| P5-2 | Scrolling/nested containers, backend-neutral | P5-1 |
| P5-3 | Conformance report categories + WPT CSS/DOM subset | независимо |
| P5-4 | Text hot-path optimization (measure caching) | P5-0 profile |
| P5-5 | SVG design ADR → `rustium-svg` spike | независимо (ADR-0051 принят; спайк реализован, итог — ADR-0052) |
| P5-6 | Standalone crate candidates/incidental fixes | после стабилизации API |

## 10. Risks and dependencies

- **Риск ложного baseline:** Criterion internal `%` не equals исторический
  doc baseline; измерения сравнимы только при одинаковых настройках и железе.
- **Риск byte-parity:** любой новый display-item/stacking/scroll field
  должен одинаково обрабатываться software и GPU; иначе parity ломается.
- **Риск CSP/security:** SVG и scroll-жесты не должны открывать сеть или
  обходить `img-src`/origin PEP.
- **Риск toolchain drift:** `stable` без pin меняет clippy/fmt/кодогенерацию.
- **Зависимости задач:** scroll → absolute CB → stacking order;
  SVG → новый ADR и сравнение зависимостей; text optimization → profile.
- **Не делать:** JIT/Android/extension API, full engine rewrite,
  placeholder APIs, новые зависимости без обоснования, compatibility
  claims без прогонов.

## 11. Measurable acceptance criteria (сводка)

- **Regression:** root cause in docs; A/B Criterion with same settings;
  no correctness regressions; improvement demonstrated with numbers.
- **Positioning:** 10+ tests across parser/style/layout/render/hit;
  software==GPU; no `fixed`/`sticky` claims.
- **Scroll:** nested container tests; clip preserved; hit respects offset;
  parity; <5% layout overhead (target, not claim).
- **SVG:** ADR accepted before code; dependency comparison documented;
  CSP/path containment tests; deterministic golden.
- **Text:** measure==pen advance invariant; golden/parity green; A/B
  optimization numbers only after profile.
- **Conformance:** machine-readable pass/fail/unsupported/skip/infra;
  fixed upstream commit; baseline raise only after green run.
- **Quality:** `unsafe_code="forbid"`, clippy/fmt/deny/tests/fuzz green,
  small commits, every ADR before major change.

## 12. Заключение

Самый важный результат аудита: **утверждение "43% regression caused by
overflow" из `docs/baselines/p4.md` не подтверждено**. Время ~1.65 ms
присутствовало уже в `v0.1.0`, overflow post-pass стоит 2–4% от layout
и при отключении не меняет результат за пределы шума. Исторический
источник роста — переход на реальные метрики шрифта (Phase 4), а
процент Criterion — сравнение с внутренним, перезаписанным baseline.

Следующий milestone может начинаться с P5-0 (фиксация methodology и
профиля measure), затемabsolute positioning и scroll. SVG, text engine
и standalone-извлечение требуют отдельных ADR и внешних потребителей.

Отчёт **не** является разрешением на реализацию. Жду явного одобрения
плана.
