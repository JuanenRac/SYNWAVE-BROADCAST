<!-- =============================================================================
SYNWAVE-BROADCAST
Copyright (C) JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
GPL-3.0-or-later - see LICENSE
============================================================================= -->

<p align="center">
  <img src="images/SYNWAVE_BANNER.svg" alt="SYNWAVE-BROADCAST banner" width="100%">
</p>

# SYNWAVE-BROADCAST

<p align="center">
  <a href="README.md">English</a> |
  <a href="README_spa.md">Español</a> |
  <a href="README_deu.md">Deutsch</a> |
  <a href="README_fra.md">Français</a> |
  <a href="README_ita.md">Italiano</a> |
  <a href="README_jpn.md">日本語</a> |
  <a href="README_zho.md">简体中文</a> |
  <b>Português</b>
</p>

**Planeamento e coordenação dos serviços no ar: perfis, continuidade e comutação em falha.**

<p align="center">
  <img src="https://img.shields.io/badge/License-GPL%203.0--or--later-D90429.svg" alt="GPL-3.0-or-later">
  <img src="https://img.shields.io/badge/Language-Rust-5E656E.svg" alt="Language: Rust">
  <img src="https://img.shields.io/badge/Version-0.0.5-D90429.svg" alt="Version: 0.0.5">
  <img src="https://img.shields.io/badge/Maturity-scaffolding-0B0B0D.svg" alt="Maturity: scaffolding">
</p>

---

**Estado real:** Este repositório está numa fase inicial. Só está implementado o indicado abaixo e nada foi executado em hardware real SYNWAVE.

---

## 📋 Resumo

| | |
|---|---|
| Versão | `0.0.5` |
| Maturidade | Fase inicial |
| Tecnologia | Rust stable |
| Destino | Linux no módulo de computação |
| Licença | GPL-3.0-or-later |
| Testes | 88 (`cargo test`) |

## 📡 O que é

Planeamento e coordenação dos serviços no ar: perfis, continuidade e comutação em falha.

O SYNWAVE é um projeto de emissor e excitador digital FM (87-108 MHz) e DAB (174-230 MHz) com saída RF de baixo nível para amplificadores externos. São objetivos de desenho, não valores medidos.

## 🧩 Arquitetura

<p align="center">
  <img src="images/architecture.svg" alt="Arquitetura" width="100%">
</p>

Coordena o servidor e a cadeia de sinal através de contratos. Não gera amostras de sinal.

## 🔧 O que existe hoje

Um crate Rust que vigia as entradas principal e de reserva de um serviço (tramas paradas, em silêncio ou danificadas, tempo de recuperação), escolhe a principal, passa à reserva e mantém silêncio quando nenhuma está saudável, e um serviço que o liga a entradas e saídas EDI, com testes no computador. Não está ligado ao servidor nem experimentado em equipamento. Uma fonte pode ainda chegar por dois caminhos de rede, reunidos pacote a pacote, com estatísticas de perdas; experimentado apenas no computador e no endereço de loopback. Uma fonte `udp` num endereço multicast IPv4 é recebida aderindo ao grupo; experimentado apenas com uma fonte simulada no endereço de loopback. Uma entrada `udp` ou `tcp` pode ser limitada aos endereços de origem indicados (desligado se não for configurado; é um filtro, não uma autenticação). O programa de FM (`synwave-fm`) mede um sinal multiplex, recebe alterações de RDS por UECP e pode sobrepor um aviso de emergência aos dados RDS, com áudio opcional no sinal simulado; tudo desligado enquanto não for ativado, sem emitir nada. O multiplex simulado pode ainda passar o áudio por um processador (controlo de nível, compressor de cinco bandas, pré-ênfase, limitador com antecipação), enviar a diferença estéreo numa só banda lateral e juntar uma SCA; cada parte está desligada se não for configurada, e o som não foi avaliado de ouvido.

## 📊 Estado do projeto

| Item | Estado |
|---|---|
| Estrutura, testes e CI | 🟡 |
| Funcionalidades | 🟡 |
| Validação em hardware real | 🔴 |

🟡 iniciado, 💡 previsto, 🔴 por fazer.

## 📂 Estrutura do repositório

```text
SYNWAVE-BROADCAST/
├── .github/
│       # Fluxos de trabalho e modelos
├── docs/
│       # Documentação e fontes das figuras
├── images/
│       # Banner, ícone e figuras
├── src/
│       # Código-fonte
├── tools/
│       # Ferramentas e validador
├── README.md, README_deu.md, README_fra.md, README_ita.md
│   README_jpn.md, README_por.md, README_spa.md, README_zho.md
│       # Este documento em oito idiomas
├── CODE_OF_CONDUCT.md, CONTRIBUTING.md, SECURITY.md
│   SUPPORT.md
│       # Contribuição, conduta, segurança e apoio
├── .gitattributes, .gitignore
│       # Definições do Git
├── Cargo.lock, Cargo.toml
│       # Configuração de compilação
├── build-test.bat, build-test.sh, build.bat, build.sh
│   test.bat, test.sh
│       # Lançadores para compilar, testar e executar
├── CHANGELOG.md
│       # Histórico de alterações
├── LICENSE
│       # Texto da licença
└── synwave.project.json
        # Manifesto do projeto
```

<p align="center">
  <img src="images/repository-structure.svg" alt="Estrutura do repositório" width="100%">
</p>

## 🚀 Primeiros passos

Verifique o repositório e depois compile e teste. As compilações também correm no GitHub Actions.

```bash
python tools/synwave_ci_validate.py
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo build
cargo test
```

## 🛡️ Segurança

Nada emite por omissão. Armar é distinto de configurar, a inibição de RF por hardware, independente, tem a última palavra, e um valor desatualizado ou em falta é desconhecido, nunca bom. Emitir exige licença na maioria dos países.

## 🔗 Repositórios relacionados

**SYNWAVE** é composto por repositórios independentes. Cada um tem a sua versão, os seus testes e o seu README; esta é a família completa:

* **[SYNWAVE-CORE](https://github.com/JuanenRac/SYNWAVE-CORE)** - O modelo comum do SYNWAVE: os contratos e definições em que os outros repositórios assentam.
* **[SYNWAVE-DOCS](https://github.com/JuanenRac/SYNWAVE-DOCS)** - A documentação pública do SYNWAVE e as ferramentas que desenham a marca e escrevem os README de todos os repositórios.
* **[SYNWAVE-SERVER](https://github.com/JuanenRac/SYNWAVE-SERVER)** - O servidor do SYNWAVE: o ponto único com que os clientes falam para a API, o estado e a orquestração.
* **[SYNWAVE-STUDIO](https://github.com/JuanenRac/SYNWAVE-STUDIO)** - A aplicação web para configurar e operar o SYNWAVE a partir de um computador.
* **[SYNWAVE-HMI](https://github.com/JuanenRac/SYNWAVE-HMI)** - A consola local do equipamento, num ecrã tátil ESP32-P4.
* **[SYNWAVE-ANDROID](https://github.com/JuanenRac/SYNWAVE-ANDROID)** - A aplicação Android para supervisionar e controlar o SYNWAVE a partir de um telemóvel ou tablet.
* **[SYNWAVE-IOS](https://github.com/JuanenRac/SYNWAVE-IOS)** - A aplicação para iPhone para supervisionar e controlar o SYNWAVE, uma adaptação da versão Android.
* **[SYNWAVE-WATCH-ANDROID](https://github.com/JuanenRac/SYNWAVE-WATCH-ANDROID)** - A aplicação Wear OS para alertas e um resumo breve do estado no pulso.
* **[SYNWAVE-MEDIA](https://github.com/JuanenRac/SYNWAVE-MEDIA)** - Ingestão de média: fontes, buffers, reamostragem e metadados antes da codificação.
* **[SYNWAVE-ENCODER](https://github.com/JuanenRac/SYNWAVE-ENCODER)** - Os motores de codificação do SYNWAVE, desenvolvidos pelo projeto.
* **[SYNWAVE-MUX](https://github.com/JuanenRac/SYNWAVE-MUX)** - Multiplexagem conforme a norma de difusão, para FM e DAB.
* **SYNWAVE-BROADCAST** (este repositório) - Planeamento e coordenação dos serviços no ar: perfis, continuidade e comutação em falha.
* **[SYNWAVE-CONTROL](https://github.com/JuanenRac/SYNWAVE-CONTROL)** - A fronteira entre os serviços e o hardware: abstração, controladores e supervisão.
* **[SYNWAVE-FPGA](https://github.com/JuanenRac/SYNWAVE-FPGA)** - O desenho da FPGA: a parte de tempo real do caminho do sinal e as suas proteções em hardware.
* **[SYNWAVE-RF](https://github.com/JuanenRac/SYNWAVE-RF)** - Controlo de RF: perfis, permissão para emitir, dados de calibração e telemetria.
* **[SYNWAVE-RF-ANALYZER](https://github.com/JuanenRac/SYNWAVE-RF-ANALYZER)** - Aquisição e medição sobre uma amostra acoplada do sinal de saída.
* **[SYNWAVE-HARDWARE](https://github.com/JuanenRac/SYNWAVE-HARDWARE)** - Os ficheiros de desenho da placa de suporte: conversores, relógios, RF de baixo nível e encravamento.
* **[SYNWAVE-PA](https://github.com/JuanenRac/SYNWAVE-PA)** - O desenho de andares de potência FM e DAB separados, com filtros e arrefecimento.
* **[SYNWAVE-POWER](https://github.com/JuanenRac/SYNWAVE-POWER)** - O desenho das fontes, da distribuição em corrente contínua, das proteções e da ordem de arranque.
* **[SYNWAVE-FIRMWARE](https://github.com/JuanenRac/SYNWAVE-FIRMWARE)** - O firmware dos controladores dos módulos: andares de potência, fontes e supervisor auxiliar.
* **[SYNWAVE-OS](https://github.com/JuanenRac/SYNWAVE-OS)** - A imagem Linux do módulo de computação, com serviços, atualização e recuperação.
* **[SYNWAVE-INFRA](https://github.com/JuanenRac/SYNWAVE-INFRA)** - Entrega: empacotamento, assinatura, listas de componentes, instalação e reversão.
* **[SYNWAVE-TOOLS](https://github.com/JuanenRac/SYNWAVE-TOOLS)** - Ferramentas de desenvolvimento: validadores, diagnóstico, análise de registos e apoios de laboratório.
* **[SYNWAVE-TEST](https://github.com/JuanenRac/SYNWAVE-TEST)** - Simuladores, vetores de conformidade e bancadas de ensaio para todo o ecossistema.
* **[SYNWAVE-SDK](https://github.com/JuanenRac/SYNWAVE-SDK)** - Bibliotecas cliente para programas que usam a API pública do SYNWAVE.
* **[SYNWAVE-UPDATER](https://github.com/JuanenRac/SYNWAVE-UPDATER)** - Encontra, instala e atualiza os repositórios SYNWAVE num computador, um projeto de cada vez, na linha de comandos ou numa janela em oito idiomas.

## 👤 Autor

**JuanenRac (Electro Hobby 3D)** · electrohobby3d@gmail.com

## 📄 Licença

Consulte [LICENSE](LICENSE) (GPL-3.0-or-later).
