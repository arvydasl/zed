# Zed: kelių repozitorijų Git panelė ir `.code-workspace` failai

Šis aplankas – atskira Zed kodo kopija su dviem pakeitimais:

1. **Git panelė rodo visas darbo srities repozitorijas vienu metu** – kiekviena turi savo
   sekciją, savo pakeitimų sąrašą ir savo commit lauką (kaip VS Code „Source Control“).
2. **Zed atidaro VS Code `.code-workspace` failus** – visi faile išvardinti aplankai
   atsidaro viename lange kaip vienas projektas, todėl Git panelėje iškart matomos visos
   jų repozitorijos.

Tai vietinis build. Jokie pakeitimai nesiunčiami į Zed ar GitHub, oficiali Zed instaliacija
neliečiama.

Šį failą Zed parodo per meniu **☰ → Multi-Repo Build: Notes and Updating** (arba komanda
`zed: open multi repository build notes`).

## Kaip atsinaujinti

Tai ne įskiepis, o atskira Zed kopija, todėl atnaujinami du atskiri dalykai:

| Kas | Kaip atsinaujina |
| --- | --- |
| **Oficialus Zed** (`%LOCALAPPDATA%\Programs\Zed`) | Pats, kaip visada. Šis build jo neliečia. |
| **Šis build** („Zed Dev“, `target\release\zed.exe`) | Pats neatsinaujina. Jį reikia perkelti ant naujesnės Zed versijos ir perkompiliuoti – žr. žemiau. |

Įskiepiu to padaryti negalima: Zed įskiepiai negali kurti ar keisti panelių. Jei tokia
galimybė ar pati funkcija atsiras oficialiame Zed
([#59221](https://github.com/zed-industries/zed/issues/59221)), šio build nebereikės.

### Paprasčiausias būdas

Atverk šį aplanką (`%USERPROFILE%\Local projects\zed-multirepo`) su Claude Code ir
parašyk: **„Atnaujink Zed bazę iki naujausios stabilios versijos.“** Jis atliks žemiau
aprašytus žingsnius, pataisys, kas nebesusikompiliuoja, paleis testus ir surinks naują
`zed.exe`.

### Rankomis

Kodas laikomas tavo viešame GitHub fork'e
(`https://github.com/arvydasl/zed`, šaka `multi-repo-git-panel`): šaka = viena
oficiali Zed versijos žyma + šio pakeitimo commit'ai. Abiejuose kompiuteriuose
nuotolinės repozitorijos vadinasi vienodai: `origin` – tavo fork'as, `upstream` –
oficialus `zed-industries/zed`.

Bazę atnaujini **viename** kompiuteryje (žingsniai 1–6), kitame tik parsisiunti
(žingsnis 7). Prieš pradėdamas uždaryk šį Zed build (kitaip `zed.exe` bus užrakintas).
Oficialus Zed gali likti atidarytas. Komandos – PowerShell (Mac'e tos pačios git ir
cargo komandos veikia `sh`).

1. Pasiruošk aplinką ir parsisiųsk naujas versijas:

   ```powershell
   $env:PATH = "$env:USERPROFILE\.cargo\bin;C:\Program Files\Microsoft Visual Studio\2022\Community\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin;$env:PATH"
   ```

   ```powershell
   Set-Location "$env:USERPROFILE\Local projects\zed-multirepo"
   ```

   ```powershell
   git fetch upstream --tags
   ```

2. Pasirink naujausią stabilią versiją (be `-pre`) ir pažiūrėk, ant kurios šaka stovi
   dabar (eilutė su `tag: v…`):

   ```powershell
   git tag --list "v*" --sort=-v:refname | Where-Object { $_ -notmatch "pre" } | Select-Object -First 3
   ```

   ```powershell
   git log --oneline --decorate -5
   ```

3. Perkelk šio pakeitimo commit'us nuo senos versijos ant naujos (pavyzdyje nuo
   `v1.32.0` ant `v1.33.0`):

   ```powershell
   git rebase --onto v1.33.0 v1.32.0 multi-repo-git-panel
   ```

4. Jei `git rebase` sustoja dėl konflikto (`CONFLICT`):
   - `crates/zed/RELEASE_CHANNEL` – faile turi likti vienas žodis `dev`;
   - kituose failuose palik abi puses: ir naują upstream kodą, ir šio pakeitimo eilutes
     (jos visos turi žodį `multi_repository`, `MultiRepository` arba `code_workspace`);
   - sutvarkęs paleisk `git add -A` ir `git rebase --continue`;
   - jei nori viską atšaukti ir grįžti, kaip buvo: `git rebase --abort`.

5. Patikrink ir surink:

   ```powershell
   cargo test -p git_ui multi_repository
   ```

   ```powershell
   cargo test -p workspace code_workspace
   ```

   ```powershell
   cargo build --release -p zed
   ```

   Jei kompiliatorius praneša klaidų faile
   `crates/git_ui/src/git_panel/multi_repository.rs`, vadinasi, upstream pakeitė Git
   panelės vidines funkcijas, kuriomis šis vaizdas naudojasi – tada reikia pataisyti kodą
   (tam ir tinka „paprasčiausias būdas“).

6. Paleisk naują `target\release\zed.exe`, o jei viskas gerai – nusiųsk į fork'ą
   (`--force-with-lease`, nes po rebase šakos istorija pasikeitė):

   ```powershell
   git push --force-with-lease origin multi-repo-git-panel
   ```

7. **Kitame kompiuteryje** parsisiųsk tą pačią šaką ir surink:

   ```sh
   git fetch origin
   git switch multi-repo-git-panel
   git reset --hard origin/multi-repo-git-panel
   cargo build --release -p zed
   ```

   `git reset --hard` išmeta tame kompiuteryje neužkomitintus šaltinio pakeitimus – jei jų
   ten nedarai, nieko neprarandi.

Jei 3–5 žingsnyje kas nors nepavyksta, niekas neprarasta: fork'e lieka ankstesnė šakos
versija, o grįžti galima su `git reset --hard origin/multi-repo-git-panel`. Senas
`zed.exe` veikia tol, kol sėkmingai nesurenki naujo.

**Kiek tai patikima.** 2026-12-10 perkėlimas surepetuotas laikinoje kopijoje nuo
`v1.32.0` ant `v1.33.0-pre` (ten upstream `git_panel.rs` pasikeitęs apie 1700 eilučių;
tada dar per `git stash`, ne `git rebase` – konfliktai abiem būdais tie patys).
Vienintelis konfliktas buvo `crates/zed/RELEASE_CHANNEL` (bandomosios versijos žymoje ten
`preview`; stabilios versijos žymoje ten `stable` ir konflikto nebūna). Po to
`cargo check -p git_ui -p workspace -p zed --tests` praėjo be jokių kodo pataisų. Testai
ir pilnas surinkimas ant tos versijos nevykdyti.

## Bazė

| | |
| --- | --- |
| Bazinė versija | Zed `v1.32.0` (stable, 2026-12-09) |
| Bazinis commit | `53049128656d3c46bf910399794d78b2ae83c10e` |
| Šaka | `multi-repo-git-panel` tavo fork'e `https://github.com/arvydasl/zed` |
| Kanalas | `dev` (žr. „Šalia oficialaus Zed“) |

Patikrinta 2026-12-10: oficialiame Zed tokios funkcijos nėra (užklausa
[#59221](https://github.com/zed-industries/zed/issues/59221) atvira, be PR), o Zed
įskiepiai negali kurti panelių (palaikoma tik: kalbos, debuggeriai, temos, ikonų temos,
snippetai, MCP serveriai). Bendruomenės prototipas
(`jadsonbr/zed`, šaka `feat/multi-repository-git-panel`, `38b6cc8`) remiasi 2026-08-02
`main`; nuo tada `git_panel.rs` upstream pasikeitė 59 commit'ais (+8047/−1275 eilučių), o
pats prototipas turi vieną commit lauką aktyvioje sekcijoje. Todėl jis neperkeltas –
parašytas atskiras, su upstream mažai besikertantis vaizdas.

## Kaip naudotis

### Git panelė

Kai darbo srityje yra daugiau nei viena repozitorija, skirtuke **Changes** rodoma:

- **Apžvalga viršuje** – kiekvienos repozitorijos pavadinimas, šaka, ahead/behind ir
  pakeitimų skaičius. Paspaudus eilutę, panelė nuslenka prie tos sekcijos ir ją išskleidžia;
  kitos sekcijos lieka kaip buvusios.
- **Sekcija kiekvienai repozitorijai** (išskleidžiama, kelios gali būti išskleistos kartu,
  rodomos ir repozitorijos be pakeitimų). Antraštėje: pavadinimas, šaka (paspaudus –
  įprastas Zed šakų pasirinkimas, susietas su ta repozitorija), ahead/behind, pakeitimų
  skaičius ir **Fetch / Pull / Push** mygtukai. Vienodų pavadinimų repozitorijos
  atskiriamos pagal kelią; pilnas kelias matomas užvedus pelę ant pavadinimo.
- **Atskiras commit laukas kiekvienoje sekcijoje** su mygtukais **Stage All**,
  **Unstage All** ir **Commit**.
- Failai sugrupuoti į **Conflicts**, **Staged**, **Changes** ir **Untracked**. Iš dalies
  paruoštas failas rodomas ir „Staged“, ir „Changes“. Prie failo – `+` (stage) arba `−`
  (unstage); prie grupės – tas pats visai grupei.
- Paspaudus failą atveriamas įprastas Zed diff (pagal nustatymą
  `git_panel.entry_primary_click_action`; `Ctrl`+paspaudimas – alternatyvus vaizdas).

Elgsena, kuri skiriasi nuo vienos repozitorijos vaizdo:

- **Commit patvirtina tik paruoštus (staged) pakeitimus.** Jei jų nėra, niekas
  nepatvirtinama – sekcijoje parodomas pranešimas su mygtuku „Stage All“.
- **Stage All neliečia neišspręstų konfliktų** (failo paruošimas reikštų, kad konfliktas
  išspręstas). Konfliktą reikia pažymėti išspręstu pačiam – `+` prie failo.
- Klaidos rodomos pačioje sekcijoje (ir įprastu Zed pranešimu apačioje).

### Klavišai

Veikia tie patys numatytieji Git panelės klavišai. Jie taikomi **tikslinei sekcijai**:

1. jei fokusas yra kurios nors sekcijos commit lauke – tai sekcijai;
2. kitu atveju – sekcijai, su kuria paskutinį kartą dirbai (paspaudei jos eilutę, mygtuką
   ar pasirinkai klaviatūra). Ji pažymėta spalvota juostele antraštės kairėje ir
   paryškinta apžvalgoje.

Tikslinė sekcija **nesikeičia**, kai atveri kito projekto failą ar kitaip pasikeičia Zed
„aktyvi repozitorija“. Pradėtas veiksmas (commit, stage, fetch, pull, push) visada baigiamas
toje repozitorijoje, kurioje buvo pradėtas.

| Veiksmas | Windows |
| --- | --- |
| Commit (tikslinė sekcija) | `Ctrl+Enter` |
| Stage All / Unstage All | `Ctrl+Space` / `Ctrl+Shift+Space` |
| Fetch / Pull / Push | `Ctrl+G Ctrl+G` / `Ctrl+G Down` / `Ctrl+G Up` |
| Judėti sąraše (per visas sekcijas) | `Up` / `Down` |
| Atverti failo diff, suskleisti / išskleisti eilutę | `Enter` |
| Suskleisti / išskleisti | `Left` / `Right` |
| Stage / unstage pasirinktą failą ar grupę | `Space` |
| Į commit lauką / atgal į sąrašą | `Tab` / `Esc` |

### Perjungimas tarp naujo ir seno vaizdo (naujas nustatymas)

Naujas nustatymas `git_panel.multi_repository_view` (numatyta `true`):

```json
{
  "git_panel": {
    "multi_repository_view": false
  }
}
```

Perjungti galima ir neredaguojant failo: mygtuku apžvalgos dešinėje, panelės „View
Options“ meniu arba komanda `git panel: toggle multi repository view`. Kai darbo srityje
viena repozitorija, visada rodomas įprastas vaizdas. Skirtukas **History** nepakeistas –
jis rodo tikslinės (aktyvios) repozitorijos istoriją.

### `.code-workspace` failai

```powershell
& "$env:USERPROFILE\Local projects\zed-multirepo\target\release\zed.exe" "C:\kelias\iki\projektai.code-workspace"
```

Veikia, kai failas perduodamas paleidžiant `zed.exe` (komandinė eilutė, nuoroda su
argumentu, „Open with“ / „Atidaryti naudojant“ Windows Explorer) ir per
**File → Open File…** (Windows'e **File → Open Folder…** leidžia rinktis tik aplankus).
Atidarius vieną kartą, tas pats aplankų rinkinys lieka **File → Open Recent** sąraše.

> **Pastaba:** File → Open File… palaikymas pridėtas 2026-12-10 po paskutinio release
> surinkimo. Jis veiks tik perrinkus `zed.exe` (`cargo build --release -p zed`, Zed turi
> būti uždarytas). Iki tol tokį failą Open File… atveria kaip tekstą.
Atidaromi visi
`folders[].path` aplankai (santykiniai keliai skaičiuojami nuo paties failo vietos,
leidžiami komentarai ir kableliai gale). Neegzistuojantys aplankai praleidžiami.
`settings`, `extensions`, `launch`, `tasks` skiltys ir nuotoliniai (`uri`) aplankai
ignoruojami. Zed įsimena atidarytų aplankų rinkinį, ne patį failą.

## Windows 11: kompiliavimas ir paleidimas

Pagal `docs/src/development/windows.md` (oficiali Zed instrukcija). Šiame kompiuteryje
jau įdiegta viskas, kas išvardinta žemiau.

Reikalavimai:

1. **Rust** per rustup (`winget install Rustlang.Rustup`). Reikiamą versiją (1.100.0)
   rustup parsisiunčia pats pagal `rust-toolchain.toml`.
2. **Visual Studio 2022**, atnaujintas iki naujausios versijos (17.13 ar vėlesnės – su
   senesniu MSVC nesusilinkuoja Zed naudojama `libwebrtc`), su komponentais:
   - „Desktop development with C++“ (`Microsoft.VisualStudio.Component.VC.Tools.x86.x64`),
   - „C++ Spectre-mitigated libs (Latest)“
     (`Microsoft.VisualStudio.Component.VC.Runtimes.x86.x64.Spectre`),
   - „Windows 11 SDK (10.0.26100)“ (`Microsoft.VisualStudio.Component.Windows11SDK.26100`),
   - „C++ CMake tools for Windows“.
3. **CMake** kelyje `PATH` (pakanka Visual Studio CMake – žr. komandą žemiau).
4. Įjungti ilgi keliai (šiame kompiuteryje jau įjungta).

Kompiliavimas (PowerShell):

```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;C:\Program Files\Microsoft Visual Studio\2022\Community\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin;$env:PATH"
```

```powershell
Set-Location "$env:USERPROFILE\Local projects\zed-multirepo"
```

```powershell
cargo build --release -p zed
```

Pirmas kompiliavimas trunka ilgai (dešimtis minučių) ir `target` aplanke užima dešimtis GB;
vėlesni – tik pasikeitusias dalis. Greitesniam bandymui tinka `cargo build -p zed`
(debug, lėtesnė programa, `target\debug\zed.exe`).

Paleidimas – per „Start“ meniu nuorodą **Zed Multi-Repo** (ji rodo į
`target\release\zed.exe`; ištrinti ją galima iš
`%APPDATA%\Microsoft\Windows\Start Menu\Programs`) arba komandine eilute:

```powershell
& "$env:USERPROFILE\Local projects\zed-multirepo\target\release\zed.exe" "C:\kelias\projektas-1" "C:\kelias\projektas-2"
```

Testai:

```powershell
cargo test -p git_ui multi_repository
```

```powershell
cargo test -p workspace code_workspace
```

## macOS: kompiliavimas ir paleidimas

**Nebandyta** – macOS niekas nekompiliuota ir nepaleista. Kodas nuo platformos
nepriklauso, žingsniai paimti iš `docs/src/development/macos.md` ir `script/bundle-mac`.

Kodas parsisiunčiamas iš tavo fork'o, todėl Mac'e tereikia klonuoti ir surinkti.

1. **Įrankiai** (vieną kartą):
   - Xcode iš App Store, vieną kartą jį paleisk ir leisk įdiegti komponentus. `.app`
     paketui (7 žingsnis) reikia Xcode 26 ar naujesnio.
   - Terminale:

     ```sh
     xcode-select --install
     sudo xcode-select --switch /Applications/Xcode.app/Contents/Developer
     sudo xcodebuild -license accept
     ```

   - [Homebrew](https://brew.sh), tada `brew install cmake`.
   - Rust: `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`, po to
     atidaryk naują terminalo langą. Reikiamą Rust versiją (1.100.0) rustup parsisiųs
     pats.

2. **Kodas iš tavo fork'o:**

   ```sh
   git clone --filter=blob:none --branch multi-repo-git-panel https://github.com/arvydasl/zed.git ~/zed-multirepo
   cd ~/zed-multirepo
   git remote add upstream https://github.com/zed-industries/zed.git
   ```

3. **Surinkimas** (pirmą kartą trunka ilgai, `target` užims dešimtis GB):

   ```sh
   cargo build --release -p zed
   ```

4. **Paleidimas:**

   ```sh
   ./target/release/zed ~/kelias/projektai.code-workspace
   ```

5. Patikra (nebūtina):

   ```sh
   cargo test -p git_ui multi_repository
   cargo test -p workspace code_workspace
   ```

6. Meniu juostoje **Zed → Multi-Repo Build: Notes and Updating** atveria šį aprašą.
   Klavišai – su `Cmd`: Commit `Cmd+Enter`, Stage All `Cmd+Ctrl+Y`, Unstage All
   `Cmd+Ctrl+Shift+Y`, Fetch / Push / Pull `Ctrl+G Ctrl+G` / `Ctrl+G Up` / `Ctrl+G Down`,
   komandų paletė `Cmd+Shift+P`.

7. **`.app` paketas** (nebūtina, kad būtų Dock / Spotlight):

   ```sh
   script/bundle-mac -i
   ```

   Sukuria ir į `/Applications` įdeda **„Zed Dev.app“** (Dev kanalas, bundle id
   `dev.zed.Zed-Dev`), todėl oficialus `Zed.app` lieka nepaliestas. Paketas pasirašomas
   vietiškai (be Apple notarizacijos), todėl pirmą kartą macOS gali paprašyti patvirtinti
   paleidimą (System Settings → Privacy & Security → Open Anyway).

Atnaujinimas Mac'e – „Kaip atsinaujinti → Rankomis“: jei bazę atnaujinai Windows'e, Mac'e
tik 7 žingsnis; jei atnaujini Mac'e, git ir cargo komandos tos pačios, tik `sh`.

## Šalia oficialaus Zed

- Šis build yra **„Zed Dev“ kanalo** (faile `crates/zed/RELEASE_CHANNEL` vietoje `stable`
  įrašyta `dev`). Dėl to jis turi atskirą tapatybę ir duomenų bazę (`db\0-dev`),
  **nesiatnaujina automatiškai** ir gali veikti tuo pat metu kaip oficialus Zed. Be šio
  pakeitimo build iš `v1.32.0` žymos laikytų save oficialiu „Zed“: dalintųsi jo duomenų
  baze, vienu egzemplioriumi ir bandytų atsinaujinti.
- Nustatymai (`%APPDATA%\Zed\settings.json`), klavišai, temos ir įskiepiai yra **bendri**
  su oficialiu Zed. Oficialus Zed nepažįsta `git_panel.multi_repository_view` – jei jį
  įrašysi į bendrą `settings.json`, oficialus Zed tą raktą pažymės kaip nežinomą, bet
  veiks. Numatytoji reikšmė `true`, tad rašyti nebūtina.
- Visiškai atskirti duomenis galima paleidžiant su
  `--user-data-dir "$env:USERPROFILE\zed-multirepo-data"` (tada nustatymai, įskiepiai ir
  duomenų bazė laikomi tik tame aplanke).
- Dev kanalas netikrina „vieno egzemplioriaus“: kiekvienas `zed.exe` paleidimas atveria
  naują procesą.
- Oficiali instaliacija (`%LOCALAPPDATA%\Programs\Zed`) ir jos atnaujinimo nustatymai
  nepakeisti.

**Grįžti į oficialią versiją:** tiesiog naudok oficialų Zed – nieko atstatyti nereikia.
Šį aplanką galima ištrinti bet kada (`target` užima daugiausia vietos). Jei į bendrą
`settings.json` įrašei `multi_repository_view`, eilutę galima pašalinti.

## Kodėl perkėlimas ant naujos versijos pigus

Pakeitimas tyčia laikomas atskirai nuo upstream kodo:

- nauji failai: `crates/git_ui/src/git_panel/multi_repository.rs`,
  `crates/git_ui/src/git_panel/multi_repository/tests.rs`,
  `crates/workspace/src/code_workspace.rs`, šis `MULTI_REPO_GIT_PANEL.md`;
- esamuose Zed failuose – tik prijungimo taškai ir trys testai (apie 250 eilučių 15 failų).

Konfliktų galima tikėtis `crates/git_ui/src/git_panel.rs` (struktūros laukas,
konstruktorius, `render`, skirtukų juosta), `crates/workspace/src/workspace.rs`
(`open_paths` pradžia ir `prompt_for_open_path_and_open`), `crates/zed/src/zed.rs` /
`app_menus.rs` (meniu punktas) ir
`crates/zed/RELEASE_CHANNEL`. Dažnesnė rizika nei konfliktai – kad upstream pervadins ar
pakeis Git panelės vidines funkcijas, kurias naudoja `multi_repository.rs`; tada reikia
pataisyti kelias kvietimo vietas.

## Pakeisti komponentai

| Failas | Kas pakeista |
| --- | --- |
| `crates/git_ui/src/git_panel/multi_repository.rs` (naujas) | Visas kelių repozitorijų vaizdas: sekcijos, commit laukai, veiksmai, klavišų tvarkymas, būsenos išsaugojimas |
| `crates/git_ui/src/git_panel/multi_repository/tests.rs` (naujas) | Testai |
| `crates/git_ui/src/git_panel.rs` | Prijungimas: laukas, inicializacija, `render`, skaitliukai, fokusas, „View Options“, nauja komanda |
| `crates/git_ui/src/git_panel_settings.rs`, `crates/settings_content/src/settings_content.rs`, `assets/settings/default.json`, `crates/settings_ui/src/page_data.rs` | Nustatymas `git_panel.multi_repository_view` |
| `crates/workspace/src/code_workspace.rs` (naujas), `crates/workspace/src/workspace.rs` (`open_paths` ir File → Open dialogo rezultatas), `crates/zed/src/zed/open_listener.rs` | `.code-workspace` failų atidarymas |
| `crates/open_path_prompt/src/open_path_prompt_tests.rs` | Testas File → Open dialogui su `.code-workspace` |
| `crates/zed/RELEASE_CHANNEL` | `stable` → `dev` |
| `crates/zed/src/zed.rs`, `crates/zed/src/zed/app_menus.rs` | Meniu punktas ir komanda, atverianti šį aprašą |
| `crates/git_ui/Cargo.toml` | Testų priklausomybė |
| `README.md` | Dvi eilutės viršuje (`> [!IMPORTANT] …`), kurių reikalauja šios repozitorijos `AGENTS.md` taisyklė agentų pakeitimams; jas pašalina žmogus, peržiūrėjęs pakeitimą |
| `docs/src/reference/all-settings.md`, `docs/src/migrate/vs-code.md` | Dokumentacija |

## Repozitorijos izoliavimo principas

- Zed duomenų sluoksnis jau yra kelių repozitorijų: kiekviena `Repository` turi savo
  užduočių eilę, būseną ir **savo commit pranešimo buferį**. Vienos repozitorijos buvo tik
  pati panelė (laukas `active_repository`).
- Naujas vaizdas visą būseną laiko **pagal repozitorijos darbinį katalogą**
  (`work_directory_abs_path`): commit redaktorius, suskleidimas, vykdomas commit, vykdoma
  nuotolinė operacija, pranešimas / klaida. Todėl Git worktree darbinės kopijos, kurios
  dalijasi ta pačia Git duomenų baze, yra atskiros sekcijos su atskirais juodraščiais.
- Kiekvienas veiksmas paspaudimo momentu **pasiima konkretų `Repository` objektą ir raktą**
  ir toliau naudoja tik juos; rezultatas grąžinamas pagal tą patį raktą. Globali „aktyvi
  repozitorija“ veiksmų tikslui nenaudojama. Vienintelė išimtis – projekto masto diff
  skirtukai (Project / Staged / Unstaged Diff), kurie Zed viduje rodo aktyvią repozitoriją:
  prieš juos atveriant ji nustatoma į paspaustos eilutės repozitoriją.
- Sėkmingas commit išvalo tik tos repozitorijos buferį, ir tik jei tekstas per tą laiką
  nepasikeitė; nesėkmingas – tekstą palieka.

## Išsaugojimas

- **Juodraščiai** išsaugomi esamu Zed mechanizmu (darbo srities duomenų bazėje, pagal
  repozitorijos kelią) ir atkuriami visoms sekcijoms atkuriant tą pačią darbo sritį.
  Pašalinus aplanką iš darbo srities, jo juodraštis išlaikomas ir grįžta aplanką pridėjus
  vėl.
- **Sekcijų ir grupių suskleidimas** išsaugomas toje pačioje duomenų bazėje atskiru raktu.
- Ribojimai: saugoma tik išsaugotoms darbo sritims (kaip ir kitos Zed panelės);
  pasirinkta eilutė ir slinkties vieta neišsaugomos; pervadinus ar perkėlus repozitorijos
  aplanką, jos juodraštis ir suskleidimas nebesusiejami.

## Patikros (2026-12-10, Windows 11, šis kompiuteris)

### Kas tikrai vykdyta

| Komanda | Rezultatas |
| --- | --- |
| `cargo test -p git_ui` | 242 testai praėjo (229 buvę + 13 naujų) |
| `cargo test -p workspace` | 313 testų praėjo (311 buvę + 2 nauji) |
| `cargo test -p open_path_prompt` | 28 testai praėjo (27 buvę + 1 naujas: File → Open su `.code-workspace`) |
| `cargo clippy -p workspace -p open_path_prompt --all-targets -- --deny warnings` | be įspėjimų |
| `cargo test -p zed` – du nauji testai (`…expands_code_workspace_files`, `…build_notes_open_from_the_menu_action`) | praėjo |
| `cargo clippy -p git_ui -p workspace --all-targets -- --deny warnings` | be įspėjimų |
| `rustfmt --check` pakeistiems failams | be skirtumų |
| `cargo build -p zed` (debug) | surinkta, paleista (žr. „Gyvai“) |
| `cargo build --release -p zed` | surinkta, paleista su laikinomis repozitorijomis |
| Atnaujinimo repeticija ant `v1.33.0-pre` (laikina kopija) | žr. „Kaip atsinaujinti“ |

Nauji testai (`crates/git_ui/src/git_panel/multi_repository/tests.rs`) ir ką jie dengia:

| Priėmimo patikra | Testas |
| --- | --- |
| 1. Dviejų repozitorijų failai ir commit laukai kartu; „Stage All“ neliečia kitos indekso | `test_every_repository_has_a_section_with_its_own_commit_editor`, `test_stage_all_only_touches_its_own_repository`, `real_git::test_real_repositories_stay_isolated` |
| 2. Skirtingi juodraščiai; commit keičia tik savo HEAD; nesėkmingas commit teksto nepraranda | `test_commit_only_changes_its_own_repository_and_draft`, `real_git::…` |
| 3. Vienodi failų vardai skirtingose repozitorijose | `test_equal_file_names_resolve_to_the_right_repository` |
| 4. Fokuso / aktyvios repozitorijos pasikeitimas vykstant operacijai | `test_started_commit_keeps_its_repository_when_focus_moves`, `test_keyboard_actions_follow_the_section_not_the_active_repository` |
| 5. Staged + unstaged tame pačiame faile, untracked, ištrynimas, konfliktas, repo be commit, detached HEAD, be upstream | `test_change_groups_and_branch_states`, `real_git::…` |
| 6. Išorinis pakeitimas; aplanko pridėjimas / pašalinimas; atkūrimas; viena repozitorija; vienodi pavadinimai; Git worktree | `test_sections_refresh_after_changes_made_outside_the_panel`, `test_sections_follow_added_and_removed_folders`, `test_drafts_and_collapsed_sections_survive_a_restored_workspace`, `test_setting_and_single_repository_use_the_regular_view`, `real_git::…` |
| 7. Windows keliai su tarpais ir ne ASCII simboliais | `real_git::…` (aplankai `repo one`, `ąžuolas š`) |
| `.code-workspace` | `code_workspace::tests::*` (2 testai `workspace` crate) |

`real_git::test_real_repositories_stay_isolated` naudoja tikrą `git`, laikiną aplanką ir
vietinius bare remote: tikrina „Stage All“, commit, push, pull, susietą Git worktree
(bendra Git duomenų bazė, atskiras indeksas ir juodraštis), repozitoriją be commit'ų,
detached HEAD ir merge konfliktą.

### Gyvai (sukompiliuotas Zed su laikinomis repozitorijomis, atskiras `--user-data-dir`)

- `zed.exe demo.code-workspace` atidarė tris aplankus (vienas su tarpu, vienas su
  lietuviškomis raidėmis) viename lange.
- Panelė parodė tris sekcijas su atskirais commit laukais, apžvalgą, grupes, konfliktą,
  ahead skaičius.
- Po pakeitimų terminale (`git add`, `git commit`, naujas failas) visos sekcijos
  atsinaujino pačios.
- Susietas Git worktree ir repozitorija be commit'ų rodomi kaip atskiros sekcijos.

Pele release build lange išbandyta (rezultatai sutikrinti su `git`):

- „Stage All“ vienoje sekcijoje paruošė tik jos failus; kitų repozitorijų indeksai
  nepasikeitė.
- Push vienoje sekcijoje nusiuntė tik jos commit į jos bare remote; dingo tik jos „↑1“.
- Vieno failo unstage (`−`), visos grupės stage (`+` prie „Untracked“), „Unstage All“.
- Sekcijos suskleidimas; apžvalgos eilutė išskleidė ir parodė sekciją, kitų nepaslėpusi.
- Failo paspaudimas atvėrė Zed „Unstaged Changes“ diff; to paties vardo failas
  (`lib/main.dart`) kitoje repozitorijoje atvėrė jos turinį.
- Fetch; šakos mygtukas atvėrė Zed šakų parinkiklį su tos sekcijos repozitorijos šakomis,
  nors aktyvi tuo metu buvo kita.
- Meniu ☰ → „Multi-Repo Build: Notes and Updating“ atvėrė šį aprašą.
- Perjungimas į seną vaizdą mygtuku ir atgal per „View Options → Multi-Repository View“.
- Suskleista sekcija liko suskleista uždarius ir vėl paleidus Zed.

### Kas nepatikrinta

- **Klaviatūra gyvame lange.** Lango valdymo įrankis į Zed gali tik spausti pele, todėl
  commit pranešimo rašymas, Commit su tekstu ir visi klavišai (`Ctrl+Enter`, `Space`,
  `Tab`, rodyklės) tikrinti tik per testus, kurie kviečia tuos pačius veiksmų apdorotojus.
- **Šakos perjungimas ir Pull gyvame lange** (parinkiklis atvertas, šaka nepasirinkta;
  pull tikrintas tik testu su tikru `git`).
- **Slinkimas su labai daug failų.**
- **Push / pull su slaptažodžiu ar SSH raktu** – bandyti tik vietiniai bare remote.
- **File → Open File…** su `.code-workspace` tikrintas tik automatiniu testu
  (`open_path_prompt` crate: `test_open_dialog_opens_folders_of_code_workspace_file`),
  gyvai – ne, nes release dar neperrinktas. „Open with“ iš Windows Explorer nebandytas
  (naudoja tą patį kelią kaip išbandyta komandinė eilutė).
- **Pervadinimas** matytas tik gyvai: neparuoštas pervadinimas rodomas kaip ištrintas
  senas ir naujas neseksamas failas (taip jį mato ir `git status`).
- Visas Zed testų rinkinys (`cargo test --workspace`) nevykdytas; iš `zed` crate vykdyti
  tik du nauji testai.
- macOS, SSH / nuotoliniai projektai, bendradarbiavimo sesijos.

## Ribojimai

- Sekcijose nėra: amend, sign-off jungiklio, AI commit pranešimo generavimo, stash,
  „discard“, medžio (tree) vaizdo, kelių failų žymėjimo, commit šablono (`commit.template`).
  Tam lieka įprastas vaizdas (perjungiamas nustatymu) – juodraščiai abiejuose vaizduose
  bendri.
- Rodomos visos repozitorijos, kurias Zed aptinka pats (šakniniai aplankai, o taip pat jo
  jau aptinkami submoduliai ir įdėtos repozitorijos). Aptikimas neplėstas: repozitorijos
  ignoruojamuose aplankuose nerodomos.
- Vienu metu vienoje repozitorijoje vykdoma viena nuotolinė operacija; skirtingose –
  nepriklausomai. Jei dvi operacijos vienu metu paprašo slaptažodžio, Zed rodo vieną
  slaptažodžio langą – antrasis pakeis pirmąjį.
- „Create Pull Request“ mygtukas po push naudoja nuorodą, kurią atspausdina pats serveris.
- Projektai per SSH / bendradarbiavimo sesiją nebandyti.
- macOS: kodas nuo platformos nepriklauso (naudojami tie patys numatytieji klavišai su
  `Cmd`), bet macOS nekompiliuota ir nebandyta – žr. „macOS: kompiliavimas ir
  paleidimas“.
