<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center"><strong>Cada pasta na sua gaveta.</strong></p>

<p align="center">Gerenciador de arquivos nativo para Linux, Windows e macOS · Pré-alfa · Projeto nº 004 de <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Linux · 0.8.0" src="https://img.shields.io/badge/Linux-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="Windows x64 · 0.8.0" src="https://img.shields.io/badge/Windows_x64-0.8.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.0"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.8.0.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Está gostando do Cajonera?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Apoie o desenvolvimento no Ko-fi" src="https://img.shields.io/badge/Apoie%20o%20desenvolvimento%20no%20Ko--fi-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <b>Português (Brasil)</b> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#destaques">Destaques</a> ·
  <a href="#personalização">Personalização</a> ·
  <a href="#my-pc-my-software">O projeto</a> ·
  <a href="#baixar-o-cajonera-073">Baixar</a> ·
  <a href="#desempenho">Desempenho</a> ·
  <a href="#instalar-com-ia">Instalar com IA</a> ·
  <a href="#instalação-manual">Instalação manual</a> ·
  <a href="#atalhos">Atalhos</a>
</p>

**Status:** a v0.8.0 adiciona barras de abas por painel, acoplamento em painéis divididos com guias, arraste de abas entre janelas (`Ctrl+N`) e uma correção em listagens de rede. [Abra uma issue](https://github.com/javicordero/cajonera/issues/new) ou fale comigo no [X](https://x.com/javicordero_dev).

[![Cajonera em ação: pastas que mostram o conteúdo, um arraste em cascata, quatro painéis e uma bola de papel na lixeira](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.webp)](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4)

[Baixar o vídeo com som](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4) · 0:39 · MP4 · 1080p60 · 15 MB

## Destaques

<table>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/cascade.webp" width="560" alt="Uma foto arrastada por quatro níveis de pastas em cascata e solta dentro da última aberta em um único gesto"><br><b>Mova arquivos entre pastas e suas subpastas</b><br>Segure um arquivo sobre uma pasta e as subpastas se abrem em cascata. Solte onde quiser, em um só gesto.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/drawer.webp" width="560" alt="Cartazes, documentos e mídias de três pastas reunidos na gaveta, um deles retirado e o restante movido para uma quarta pasta"><br><b>A gaveta</b><br>Reúna arquivos de várias pastas e depois copie ou mova todos para um só lugar.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" alt="Pastas que mostram suas fotos quando o cursor passa por cima"><br><b>Pastas que mostram o que guardam</b><br>Passe o cursor e os arquivos aparecem.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" alt="Três fotos selecionadas com um retângulo e arrastadas em pilha para uma pasta"><br><b>Arraste arquivos em pilha</b><br>Selecione vários e mova todos de uma vez.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/panes.webp" alt="A janela dividida em até quatro painéis e fotos arrastadas de um para outro"><br><b>Vários painéis</b><br>Um, dois em colunas, dois em linhas, três ou quatro. Arraste arquivos de um para outro e salve seus layouts.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" alt="Uma pasta mudando para a visualização Fotos, percorrendo três anos e voltando a um mês"><br><b>Visualização Fotos</b><br>Suas imagens sem cortes, com uma linha do tempo para ir a qualquer mês ou ano.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" alt="Limpeza de caches seguros e depois a escolha de um download grande em Itens pesados"><br><b>Liberar espaço</b><br>Limpe caches seguros e revise os itens mais pesados antes de excluir qualquer coisa.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" alt="Um documento amassado em uma bola de papel e arremessado em uma lixeira"><br><b>Arremessar na lixeira</b><br>Amasse o arquivo e acerte a cesta: uma gloriosa bobagem.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/previews.webp" width="400" alt="Uma pasta Downloads cujos ícones crescem para mostrar a página, a capa ou o quadro de cada arquivo"><br><b>Reconheça cada arquivo de relance</b><br>Veja a página, a capa ou o quadro que ele guarda, ou um ícone do seu tipo.</td>
  </tr>
</table>

- **Início**: uma nova aba mostra arquivos e pastas fixados, favoritos, layouts, itens recentes e discos, com um campo para ir a qualquer pasta.
- **Pesquisa por categoria**: sem índice, com miniaturas e navegação pelo teclado; pasta atual ou subpastas.
- **Um menu de contexto com pesquisa**: clique com o botão direito e digite para encontrar uma ação, e fixe no topo as que você mais usa.
- **Marcadores da web**: guarde links em coleções ao lado das suas pastas.
- **Dispositivos conectados**: envie arquivos com o KDE Connect e navegue por dispositivos SFTP pareados quando disponíveis.
- **Locais de rede**: abra pela barra lateral as montagens de rede existentes no sistema e as conexões do Windows memorizadas; o Cajonera não procura servidores nem cria conexões.
- **Visualizações**: detalhes, lista, ícones e colunas, agrupamento por tipo, tamanho das pastas, abas e pré-visualização (`F11`). Cada pasta pode lembrar sua visualização e ordenação, e aplicá-las às pastas de dentro (`Ctrl+Shift+S`).
- **Mais detalhes úteis**: veja os formatos de arquivo em Propriedades, complete caminhos na trilha de navegação e personalize ícones e cores das pastas.
- **Sua barra de ferramentas**: clique com o botão direito nela para escolher as ações, a ordem e quais mostram texto.
- **Operações seguras**: conflitos, progresso, cancelamento e uma lixeira da qual dá para restaurar.
- **Combina com o seu desktop**: tema escuro, claro ou do sistema, em inglês, espanhol, francês, alemão, italiano, português do Brasil, chinês simplificado e tradicional, japonês e coreano.

## Personalização

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/colors.webp" alt="Cajonera mudando do tema escuro para o claro e para o cinza escuro nas Configurações, escolha da cor de destaque e do tom do fundo em rodas de cores, inclusão de uma imagem de fundo e redução da opacidade da janela"><br><b>Deixe do seu jeito</b><br>Escolha um tema claro, escuro ou cinza escuro, a cor de destaque e o tom do fundo, adicione uma imagem de fundo e ajuste a opacidade da janela, tudo com prévia ao vivo.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" alt="Personalização da barra lateral na janela de propriedades: exibindo Etiquetas, arrastando Dispositivos para o painel inferior, escolhendo ícones e cores em rodas de cores e ativando os divisores de seção"><br><b>Uma barra lateral do seu jeito</b><br>Organize as seções nos painéis superior e inferior, escolha ícones e cores, mostre etiquetas e recentes e ajuste a densidade.</td>
  </tr>
</table>

## My PC, My Software

<p align="center"><a href="https://mypcmysoftware.com/en/"><img src="docs/assets/mypc-suite.webp" width="100%" alt="My PC My Software: um computador antigo digitando 4 8 15 16 23 42 na tela"></a></p>

O Cajonera é o projeto **nº 004** de **My PC, My Software**.

Os outros projetos:

- **#001** [Capturador](https://github.com/javicordero/capturador): Capturas de tela em lote.
- **#002** [Cacharrito](https://github.com/javicordero/cacharrito): Terminal que sugere comandos enquanto você digita.
- **#003** [Marco](https://github.com/javicordero/marco): Visualizador de imagens que permite copiar o texto de uma foto.

A história é esta:

Eu queria criar alguma coisa, mas não conseguia decidir o quê. Então pensei: por que não tudo?

Comecei com uma instalação limpa do Arch Linux e passei a criar cada aplicativo de que precisava.

[Conheça My PC, My Software →](https://mypcmysoftware.com/en/)

## Baixar o Cajonera 0.8.0

O Linux precisa da glibc 2.35 ou posterior (Ubuntu 22.04 ou mais recente). O instalador do Windows é por usuário e não é assinado, então o SmartScreen pode exibir um aviso.

| Plataforma | Download direto |
| --- | --- |
| Windows x64 | [Instalador (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x64-portable.zip) |
| Debian / Ubuntu amd64 | [Pacote (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera_0.8.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Pacote (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/cajonera-0.8.0-1.x86_64.rpm) |
| Linux x86_64 | [Instalação por usuário (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-x86_64.AppImage) |
| macOS · Apple Silicon (experimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-arm64.zip) |
| macOS · Intel (experimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.0/Cajonera-0.8.0-macos-x86_64.zip) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.8.0/SHA256SUMS) · [Notas da versão](docs/release-notes-0.8.0.md)

Ainda falta testá-lo em um desktop KDE Plasma real e em mais computadores Windows: qualquer relato ajuda.

## Experimental macOS support

macOS support is experimental on Apple Silicon (`aarch64`) and Intel (`x86_64`). It uses Metal rendering and native `⌘` shortcuts. The integrated Trash view reads `~/.Trash`; it also provides a direct shortcut to Privacy Settings for Full Disk Access and a Finder fallback. Cajonera can reveal items in Finder, open Terminal, and browse external volumes.

Get the ZIP for your Mac from the [downloads](#baixar-o-cajonera-073), open it and move `Cajonera.app` to `~/Applications`. Apple has not checked the app, so macOS blocks it the first time: after trying to open it, go to **System Settings → Privacy & Security** and press **Open Anyway**.

You can also build the app from source and package the ZIP:

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

Install for the current user in `~/Applications`. The installer asks interactively, with `[y/N]` defaulting to No, before changing the default file manager; it creates an automatic backup and can cleanly restore Finder:

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.8.0-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

The bundle has a provisional ad-hoc signature only: it has no Developer ID signature or notarization. The app does not update itself: download the new ZIP of each version.

## Desempenho

O Cajonera é escrito em Rust sobre o [Rune](https://github.com/anomalyco/rune), sem navegador embutido. Pastas grandes são carregadas aos poucos e as visualizações só desenham o que está visível.

**Windows 11 · desktop · Ryzen 7 7800X3D · RTX 4080 SUPER**

| Medida | Resultado |
| :--- | ---: |
| Primeiro quadro (mediana, 6 inicializações) | **0,23 s** |
| Memória em repouso | **115 MiB** |
| Memória com 10.000 itens | **121 MiB** |
| CPU em repouso | **0,1%** de um núcleo |

São cenas de demonstração, não pastas reais, em uma máquina rápida: o notebook de referência (HP Pavilion 15) ainda não foi medido. [Método e detalhes](docs/performance.md).

## Instalar com IA

Para instalar a partir do código-fonte no Linux, cole este bloco em um agente com acesso ao terminal.

```text
Instale o Cajonera para o meu usuário do Linux a partir do repositório público
https://github.com/javicordero/cajonera (v0.8.0).
Verifique os requisitos em docs/install.md: o rustup seleciona o Rust
1.100.1 a partir de rust-toolchain.toml, e o Linux precisa de libxkbcommon,
wayland e um driver Vulkan funcional. Use uma cópia limpa e não use sudo.
Na raiz do repositório, pare se alguma etapa falhar:
cargo build --release --locked -p cajonera
./packaging/install.sh
Verifique o executável e a entrada de desktop:
test -x ~/.local/bin/cajonera
test -f ~/.local/share/applications/cajonera.desktop
Diga como abri-lo ou o que está faltando.
```

## Instalação manual

Com um pacote Linux dos [downloads](#baixar-o-cajonera-073), execute o comando da sua distribuição. O `.rpm` não é assinado:

```sh
sudo apt install ./cajonera_0.8.0-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.8.0-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.8.0-1.x86_64.rpm      # openSUSE
```

Para compilar você mesmo:

Você precisa do [rustup](https://rustup.rs/) (o repositório fixa o Rust **1.100.1**), do Git e, no Linux, de `libxkbcommon`, `wayland` e um driver Vulkan funcional. Com `ffprobe` e `pdfinfo` no PATH, Propriedades mostra mais detalhes de mídia e PDF.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, instala em ~/.local
```

No Windows x64, o executável é `target\release\cajonera.exe`. Para gerar os pacotes, consulte [Empacotamento](packaging/README.md).

## Atalhos

| Ação | Teclas |
| --- | --- |
| Nova aba / fechar aba | `Ctrl+T` / `Ctrl+W` |
| Mover aba para a esquerda / direita | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| Nova janela | `Ctrl+N` |
| Dividir para a direita / para baixo | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1, 2 verticais, 2 horizontais, 3 ou 4 painéis | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| Focar painel 1–4 / fechar painel | `Alt+1…4` / `Alt+Shift+W` |
| Editar local / pesquisar | `Ctrl+L` / `Ctrl+F` |
| Pesquisar em subpastas | `Ctrl+Shift+F` |
| Arquivos ocultos | `Ctrl+H` |
| Pré-visualização / propriedades | `F11` / `Alt+Enter` |
| Terminal aqui / configurações | `F4` / `Ctrl+,` |

[Todos os atalhos](docs/shortcuts.md).

## Documentação e privacidade

O Cajonera não tem contas nem telemetria. Configurações, sessão e miniaturas ficam no seu computador, os arquivos excluídos vão para a lixeira do sistema e a pesquisa não mantém índice.

[Instalação](docs/install.md) · [Compilação](docs/build.md) · [Recursos](docs/features.md) · [Arquitetura](docs/architecture.md) · [Design](docs/design.md) · [Desempenho](docs/performance.md) · [Licença MIT](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
