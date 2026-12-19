<p align="center">
  <img src="images/SYNWAVE_BANNER.svg" alt="SYNWAVE-BROADCAST banner" width="100%">
</p>

# SYNWAVE-BROADCAST

<p align="center">
  <a href="README.md">English</a> |
  <b>Español</b> |
  <a href="README_deu.md">Deutsch</a> |
  <a href="README_fra.md">Français</a> |
  <a href="README_ita.md">Italiano</a> |
  <a href="README_jpn.md">日本語</a> |
  <a href="README_zho.md">简体中文</a> |
  <a href="README_por.md">Português</a>
</p>

**Planificación y coordinación de los servicios en emisión: perfiles, continuidad y conmutación por fallo.**

<p align="center">
  <img src="https://img.shields.io/badge/License-GPL%203.0--or--later-D90429.svg" alt="GPL-3.0-or-later">
  <img src="https://img.shields.io/badge/Language-Rust-5E656E.svg" alt="Language: Rust">
  <img src="https://img.shields.io/badge/Version-0.0.1-D90429.svg" alt="Version: 0.0.1">
  <img src="https://img.shields.io/badge/Maturity-scaffolding-0B0B0D.svg" alt="Maturity: scaffolding">
</p>

---

**Estado real:** Este repositorio es un esqueleto. No hay nada implementado más allá de lo que se indica abajo y nada se ha probado en hardware real de SYNWAVE.

---

## 📋 De un vistazo

| | |
|---|---|
| Versión | `0.0.1` |
| Madurez | Esqueleto |
| Tecnología | Rust stable |
| Destino | Linux en el módulo de cómputo |
| Licencia | GPL-3.0-or-later |

## 📡 Qué es

Planificación y coordinación de los servicios en emisión: perfiles, continuidad y conmutación por fallo.

SYNWAVE es un proyecto de transmisor y excitador digital FM (87-108 MHz) y DAB (174-230 MHz) con salida RF de bajo nivel para amplificadores externos. Son objetivos de diseño, no cifras medidas.

## 🧩 Arquitectura

<p align="center">
  <img src="images/architecture.svg" alt="Arquitectura" width="100%">
</p>

Coordina el servidor y la cadena de señal mediante contratos. No genera muestras de señal.

## 🔧 Qué hay hoy

Un paquete Rust que elige la fuente principal, pasa a la de respaldo y se queda en silencio cuando ninguna está sana, con pruebas.

## 📊 Estado del proyecto

| Elemento | Estado |
|---|---|
| Esqueleto, pruebas y CI | 🟡 |
| Funciones | 💡 |
| Validación en hardware real | 🔴 |

🟡 empezado, 💡 previsto, 🔴 sin hacer.

## 📂 Estructura del repositorio

```text
SYNWAVE-BROADCAST/
├── .github/
│       # Flujos de trabajo y plantillas
├── docs/
│       # Documentación y fuentes de las figuras
├── images/
│       # Banner, icono y figuras
├── src/
│       # Código fuente
├── tools/
│       # Herramientas y validador del repositorio
├── README.md, README_deu.md, README_fra.md, README_ita.md
│   README_jpn.md, README_por.md, README_spa.md, README_zho.md
│       # Este documento en ocho idiomas
├── CODE_OF_CONDUCT.md, CONTRIBUTING.md, SECURITY.md
│   SUPPORT.md
│       # Contribución, conducta, seguridad y soporte
├── .gitattributes, .gitignore
│       # Ajustes de Git
├── Cargo.lock, Cargo.toml
│       # Configuración de compilación
├── build-test.bat, build-test.sh, build.bat, build.sh
│   test.bat, test.sh
│       # Lanzadores para compilar, probar y ejecutar
├── CHANGELOG.md
│       # Historial de cambios
├── LICENSE
│       # Texto de la licencia
└── synwave.project.json
        # Manifiesto del proyecto
```

<p align="center">
  <img src="images/repository-structure.svg" alt="Estructura del repositorio" width="100%">
</p>

## 🚀 Primeros pasos

Comprueba el repositorio y después compílalo y pruébalo. Las compilaciones se ejecutan además en GitHub Actions.

```bash
python tools/synwave_ci_validate.py
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo build
cargo test
```

## 🛡️ Seguridad

Nada transmite por defecto. Armar es distinto de configurar, la inhibición de RF por hardware, independiente, tiene la última palabra y un dato caducado o ausente es desconocido, nunca correcto. Transmitir requiere licencia en la mayoría de países.

## 🔗 Repositorios relacionados

[SYNWAVE-CORE](https://github.com/JuanenRac/SYNWAVE-CORE), [SYNWAVE-DOCS](https://github.com/JuanenRac/SYNWAVE-DOCS), [SYNWAVE-SERVER](https://github.com/JuanenRac/SYNWAVE-SERVER), [SYNWAVE-STUDIO](https://github.com/JuanenRac/SYNWAVE-STUDIO), [SYNWAVE-HMI](https://github.com/JuanenRac/SYNWAVE-HMI), [SYNWAVE-ANDROID](https://github.com/JuanenRac/SYNWAVE-ANDROID), [SYNWAVE-WATCH-ANDROID](https://github.com/JuanenRac/SYNWAVE-WATCH-ANDROID), [SYNWAVE-MEDIA](https://github.com/JuanenRac/SYNWAVE-MEDIA), [SYNWAVE-ENCODER](https://github.com/JuanenRac/SYNWAVE-ENCODER), [SYNWAVE-MUX](https://github.com/JuanenRac/SYNWAVE-MUX), [SYNWAVE-CONTROL](https://github.com/JuanenRac/SYNWAVE-CONTROL), [SYNWAVE-FPGA](https://github.com/JuanenRac/SYNWAVE-FPGA), [SYNWAVE-RF](https://github.com/JuanenRac/SYNWAVE-RF), [SYNWAVE-RF-ANALYZER](https://github.com/JuanenRac/SYNWAVE-RF-ANALYZER), [SYNWAVE-HARDWARE](https://github.com/JuanenRac/SYNWAVE-HARDWARE), [SYNWAVE-PA](https://github.com/JuanenRac/SYNWAVE-PA), [SYNWAVE-POWER](https://github.com/JuanenRac/SYNWAVE-POWER), [SYNWAVE-FIRMWARE](https://github.com/JuanenRac/SYNWAVE-FIRMWARE), [SYNWAVE-OS](https://github.com/JuanenRac/SYNWAVE-OS), [SYNWAVE-INFRA](https://github.com/JuanenRac/SYNWAVE-INFRA), [SYNWAVE-TOOLS](https://github.com/JuanenRac/SYNWAVE-TOOLS), [SYNWAVE-TEST](https://github.com/JuanenRac/SYNWAVE-TEST), [SYNWAVE-SDK](https://github.com/JuanenRac/SYNWAVE-SDK), [SYNWAVE-UPDATER](https://github.com/JuanenRac/SYNWAVE-UPDATER)

## 📄 Licencia

Consulte [LICENSE](LICENSE) (GPL-3.0-or-later).
