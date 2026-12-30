<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center">Gerenciador de arquivos nativo para Linux, Windows e macOS · Pré-alfa · Projeto nº 004 de <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.2"><img alt="Linux · 0.8.2" src="https://img.shields.io/badge/Linux-0.8.2-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.2"><img alt="Windows x64 · 0.8.2" src="https://img.shields.io/badge/Windows_x64-0.8.2-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.8.2"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.8.2.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Está gostando do Cajonera?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Apoie o desenvolvimento no Ko-fi" src="https://img.shields.io/badge/Apoie%20o%20desenvolvimento%20no%20Ko--fi-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <b>Português (Brasil)</b> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#recursos">Recursos</a> ·
  <a href="#do-seu-jeito">Do seu jeito</a> ·
  <a href="#baixar">Baixar</a> ·
  <a href="#instalação">Instalação</a> ·
  <a href="#atalhos">Atalhos</a> ·
  <a href="#desempenho">Desempenho</a> ·
  <a href="#my-pc-my-software">O projeto</a>
</p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><img src="Cajonera-004.webp" width="100%" alt="Cajonera em ação: arquivos reunidos na gaveta, abas arrastadas para painéis divididos, pastas que mostram o conteúdo, seis temas e uma bola de papel na lixeira"></a></p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><b>▶ Assistir ao vídeo com som</b></a> · 2:06 · 1080p60 · 30 MB</p>

**Status:** a v0.8.2 é uma pré-alfa. Ela traz ações personalizadas nos menus de contexto, renomeação em lote com `F2`, pré-visualizações mais completas no Quick Look, um mapa de uso do disco, um modo seletor de arquivos e menos trabalho em segundo plano. [Abra uma issue](https://github.com/javicordero/cajonera/issues/new) ou fale comigo no [X](https://x.com/javicordero_dev).

## Recursos

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/drawer.webp" width="100%" alt="Arquivos de Janeiro, Retratos e Design soltos na gaveta e copiados juntos para Seleção"><br><b>A gaveta</b><br>Pegue arquivos de pastas diferentes, continue navegando com a gaveta aberta e depois copie ou mova todos para um só lugar.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/tabs.webp" width="100%" alt="Abas arrastadas para o lado, para baixo e para cima até formar quatro painéis, e uma copiada segurando Ctrl"><br><b>Abas que viram painéis</b><br>Arraste uma aba para qualquer borda e ela se acopla ali, até quatro painéis com suas próprias abas. Segure <code>Ctrl</code> para copiá-la.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/cascade.webp" width="100%" alt="Uma foto segurada sobre uma pasta: as subpastas se abrem uma após a outra até ela ser solta três níveis abaixo"><br><b>Pastas em cascata</b><br>Segure um arquivo sobre uma pasta e as subpastas se abrem em sequência. Solte na profundidade que quiser, em um único arraste.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/search.webp" width="100%" alt="Ctrl+P na pasta Design: ao digitar Luna aparece uma foto guardada em Arquivo, Agosto, e vai direto até ela"><br><b>Pesquise no PC inteiro com <code>Ctrl+P</code></b><br>Onde quer que você esteja, ele encontra arquivos e pastas em qualquer lugar do computador e leva você até lá.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/palette.webp" width="100%" alt="Ctrl+J abre a paleta: digitar split r divide a janela e digitar photos muda a visualização"><br><b>Qualquer ação com <code>Ctrl+J</code></b><br>Digite o que você quer fazer, como dividir o painel, ordenar por tamanho ou criar uma pasta, e pressione <code>Enter</code>. O atalho aparece ao lado.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/archives.webp" width="100%" alt="Cats.7z aberto como uma pasta, extraído em Picks por uma janela do Cajonera e a pasta Portraits compactada em RAR"><br><b>Seu compactador, dentro do gerenciador de arquivos</b><br>Abra ZIP, 7z, RAR e TAR como qualquer outra pasta, extraia onde quiser e compacte em seis formatos. Sem instalar outro programa.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-extract.webp" width="100%" alt="Duas fotos escolhidas dentro de Cats.7z e extraídas sozinhas"><br><b>Extraia só o que precisa</b><br>Entre no arquivo compactado, escolha alguns arquivos e extraia só esses.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-compress.webp" width="100%" alt="A pasta Portraits compactada com outro nome, em 7z e no nível máximo"><br><b>Compacte do seu jeito</b><br>Escolha o nome, o formato e o nível: rápido, normal ou máximo. Usa todos os núcleos do processador, menos um.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/windows.webp" width="100%" alt="Uma aba arrastada para fora da janela vira uma nova janela e depois volta"><br><b>Abas entre janelas</b><br>Arraste uma para fora e ela abre em sua própria janela. Traga de volta quando quiser.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" width="100%" alt="Três fotos arrastadas em pilha, trocando de aba antes de soltar"><br><b>Arraste arquivos em pilha</b><br>Mova vários de uma vez e troque de aba sem soltar.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" width="100%" alt="Pastas cujas fotos aparecem quando o cursor passa por cima"><br><b>Pastas que mostram o que guardam</b><br>Passe o cursor sobre uma pasta e os arquivos aparecem, sem abri-la.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/quick-look.webp" width="100%" alt="A barra de espaço abre uma foto e depois um arquivo de texto na visualização rápida"><br><b>Visualização rápida</b><br>Pressione <code>Espaço</code> para ver uma foto ou ler um arquivo de texto, e de novo para fechar.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" width="100%" alt="A visualização Fotos com imagens panorâmicas, verticais e quadradas, rolando pelos meses"><br><b>Visualização Fotos</b><br>Cada foto inteira, sem cortes, com uma linha do tempo para ir a qualquer mês.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/previews.webp" width="100%" alt="Ícones que crescem para mostrar a capa de um PDF, uma planilha, uma foto, um quadro de vídeo e a capa de um livro"><br><b>Reconheça cada arquivo de relance</b><br>A página, a capa ou o quadro que ele guarda, ou um ícone do seu tipo. <code>Ctrl</code> + roda do mouse muda o tamanho.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" width="100%" alt="Liberar espaço encontra duas cópias da mesma foto e seleciona uma delas"><br><b>Liberar espaço</b><br>Limpe caches seguros, revise os arquivos mais pesados e encontre duplicados. Uma cópia sempre fica.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" width="100%" alt="Um desenho amassado em uma bola de papel que bate no aro e cai na lixeira"><br><b>Arremessar na lixeira</b><br>Amasse o arquivo e acerte a cesta. Uma gloriosa bobagem.</td>
  </tr>
</table>

## Do seu jeito

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/themes.webp" width="100%" alt="A mesma janela em roxo, rosa-claro, verde, azul-claro, pêssego-claro e meia-noite"><br><b>Suas cores</b><br>Escuro, claro ou cinza, com sua cor de destaque, tom do fundo, imagem e opacidade.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/views.webp" width="100%" alt="Lembrar aqui mantém uma pasta em fotos e outra em lista"><br><b>Cada pasta com sua visualização</b><br>Fotos aqui, lista ali. Ele lembra a visualização e a ordem, e pode aplicá-las às pastas de dentro.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/home.webp" width="100%" alt="Uma pasta fixada no Início e um bloco oculto exibido de novo"><br><b>Um Início só seu</b><br>Itens fixados, favoritos, layouts, recentes, discos e etiquetas em cada nova aba. Mova ou oculte cada bloco.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/menu.webp" width="100%" alt="Digitando no menu de contexto para encontrar Adicionar à gaveta e fixando no topo"><br><b>Um menu com pesquisa</b><br>Clique com o botão direito, digite para encontrar uma ação e fixe as que você mais usa.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/toolbar.webp" width="100%" alt="O botão Compartilhar arrastado para a barra de ferramentas"><br><b>Sua barra de ferramentas</b><br>Escolha os botões, a ordem e quais mostram texto.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/shortcuts.webp" width="100%" alt="O atalho de pesquisa no PC inteiro mudando de Ctrl+P para Ctrl+K"><br><b>Seus atalhos</b><br>Mude as teclas de cada ação nas Configurações.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/identity.webp" width="100%" alt="Uma pasta pintada de rosa, outra com um gato como ícone e um arquivo com uma etiqueta"><br><b>Cores, ícones e etiquetas</b><br>Pinte uma pasta, use uma imagem como ícone e coloque etiquetas nos arquivos.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" width="100%" alt="Os ícones das seções da barra lateral mudando de roxo para laranja em uma roda de cores"><br><b>Uma barra lateral do seu jeito</b><br>Organize as seções em dois painéis e escolha ícones, cores e densidade.</td>
  </tr>
</table>

## E muito mais

**Navegar e encontrar**

- **Quatro visualizações:** detalhes, lista, ícones e colunas, com o tamanho das pastas e os arquivos ocultos (`Ctrl+H`).
- **Filtros:** por tipo, data e tamanho, e você pode salvar os que repete.
- **Pesquisa em uma pasta:** enquanto você digita, com ou sem subpastas (`Ctrl+Shift+F`).
- **Painel de pré-visualização:** imagem, texto e detalhes do arquivo selecionado (`F11`).
- **Layouts salvos:** abra seu conjunto de painéis e pastas quando precisar.
- **Sessão:** ele reabre com as mesmas abas e painéis. `Ctrl+Alt+W` recupera uma aba fechada.
- **Marcadores da web:** guarde links em coleções ao lado das suas pastas.

**Trabalhar com arquivos**

- **Desfazer e refazer:** `Ctrl+Z` e `Ctrl+Shift+Z`, com histórico (`Ctrl+Alt+Z`).
- **Cópias sob controle:** progresso, cancelamento e uma escolha em cada conflito: ignorar, renomear, manter os dois, mesclar ou substituir.
- **Colar imagens:** `Ctrl+V` salva uma captura de tela ou imagem copiada como PNG na pasta atual.
- **Arquivos compactados:** navegue por `.zip`, `.tar`, `.tar.gz`, `.tar.xz`, `.tar.zst`, `.7z`, `.rar` (e `.iso` quando `bsdtar` estiver disponível) como pastas somente leitura, abra arquivos dentro deles, extraia com segurança usando um seletor de pastas integrado e compacte em paralelo para ZIP, tar.gz, tar.xz, tar.zst, 7z e RAR.
- **Lixeira:** veja o que há dentro e restaure.
- **Propriedades:** tamanho em disco, permissões, detalhes de fotos, vídeos e PDF, e SHA-256.

**Seu computador e além**

- **Unidades:** o espaço livre à vista. No Linux, monte e ejete pela barra lateral.
- **Rede:** abre pastas de rede já montadas no sistema (SMB, NFS, SSHFS, WebDAV) e as conexões que o Windows memoriza. Não procura servidores nem cria conexões.
- **Celulares:** envia arquivos com o KDE Connect e navega por dispositivos pareados, no Linux.
- **Seu sistema:** abra com qualquer aplicativo, um terminal na pasta (`F4`) e o Cajonera como gerenciador de arquivos padrão, se quiser.
- **Dez idiomas:** inglês, espanhol, francês, alemão, italiano, português do Brasil, chinês simplificado e tradicional, japonês e coreano.

## Baixar

**Cajonera 0.8.2**

O Linux precisa da glibc 2.35 ou posterior (Ubuntu 22.04 ou mais recente). O instalador do Windows é por usuário e não é assinado, então o SmartScreen pode exibir um aviso.

| Plataforma | Download direto |
| --- | --- |
| Windows x64 | [Instalador (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.8.2/Cajonera-0.8.2-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.8.2/Cajonera-0.8.2-x64-portable.zip) |
| Debian / Ubuntu amd64 | [Pacote (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.8.2/cajonera_0.8.2-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Pacote (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.8.2/cajonera-0.8.2-1.x86_64.rpm) |
| Linux x86_64 | [Instalação por usuário (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.8.2/Cajonera-0.8.2-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.8.2/Cajonera-0.8.2-x86_64.AppImage) |
| macOS · Apple Silicon (experimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.2/Cajonera-0.8.2-macos-arm64.zip) |
| macOS · Intel (experimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.8.2/Cajonera-0.8.2-macos-x86_64.zip) |

As versões ZIP portáteis do Windows são extraídas em uma pasta com permissão de escrita. Mantenha `portable.txt` ao lado do executável para salvar configurações, estado e cache em `data/`; ao removê-lo, volta a usar `%APPDATA%` e `%LOCALAPPDATA%` sem migrar dados. Para atualizar, baixe um novo ZIP e preserve `data/`.

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.8.2/SHA256SUMS) · [Notas da versão](docs/release-notes-0.8.2.md)

Ainda falta testá-lo em um desktop KDE Plasma real e em mais computadores Windows: qualquer relato ajuda.

## Instalação

No Windows, abra o instalador. No Linux, execute o comando da sua distribuição junto ao pacote baixado (o `.rpm` não é assinado):

```sh
sudo apt install ./cajonera_0.8.2-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.8.2-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.8.2-1.x86_64.rpm      # openSUSE
```

<details>
<summary><b>macOS (experimental)</b></summary>

O suporte ao macOS é experimental em Apple Silicon (`aarch64`) e Intel (`x86_64`). Ele usa renderização Metal e atalhos nativos com `⌘`. A visualização da Lixeira integrada lê `~/.Trash`; também oferece um atalho direto para os ajustes de privacidade do Acesso Total ao Disco e o Finder como alternativa. O Cajonera pode mostrar itens no Finder, abrir o Terminal e navegar por volumes externos.

Pegue o ZIP do seu Mac nos [downloads](#baixar), abra-o e mova `Cajonera.app` para `~/Applications`. A Apple não verificou o app, então o macOS o bloqueia na primeira vez: depois de tentar abri-lo, vá em **Ajustes do Sistema → Privacidade e Segurança** e clique em **Abrir Mesmo Assim**.

Você também pode compilar o app a partir do código-fonte e gerar o ZIP:

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

Instale para o usuário atual em `~/Applications`. O instalador pergunta, com `[y/N]` (Não) como padrão, antes de mudar o gerenciador de arquivos padrão; ele cria um backup automático e pode restaurar o Finder sem deixar rastros:

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.8.2-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

O pacote tem apenas uma assinatura ad hoc provisória: não tem assinatura Developer ID nem notarização. O app não se atualiza sozinho: baixe o novo ZIP de cada versão.

</details>

<details>
<summary><b>Compilar a partir do código-fonte</b></summary>

Você precisa do [rustup](https://rustup.rs/) (o repositório fixa o Rust **1.100.1**), do Git e, no Linux, de `libxkbcommon`, `wayland` e um driver Vulkan funcional. Com `ffprobe` e `pdfinfo` no PATH, Propriedades mostra mais detalhes de mídia e PDF.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, instala em ~/.local
```

No Windows x64, o executável é `target\release\cajonera.exe`. Para gerar os pacotes, consulte [Empacotamento](packaging/README.md).

</details>

<details>
<summary><b>Instalar com IA</b></summary>

Para instalar a partir do código-fonte no Linux, cole este bloco em um agente com acesso ao terminal.

```text
Instale o Cajonera para o meu usuário do Linux a partir do repositório público
https://github.com/javicordero/cajonera (v0.8.2).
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

</details>

## Atalhos

| Ação | Teclas |
| --- | --- |
| Nova aba / fechar aba | `Ctrl+T` / `Ctrl+W` |
| Mover aba para a esquerda / direita | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| Nova janela | `Ctrl+N` |
| Dividir para a direita / para baixo | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1, 2 verticais, 2 horizontais, 3 ou 4 painéis | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| Focar painel 1–4 / fechar painel | `Alt+1…4` / `Alt+Shift+W` |
| Pesquisar no PC inteiro | `Ctrl+P` |
| Encontrar e executar qualquer ação | `Ctrl+J` |
| Editar local / pesquisar | `Ctrl+L` / `Ctrl+F` |
| Pesquisar em subpastas | `Ctrl+Shift+F` |
| Arquivos ocultos | `Ctrl+H` |
| Visualização rápida | `Espaço` |
| Desfazer / refazer | `Ctrl+Z` / `Ctrl+Shift+Z` |
| Pré-visualização / propriedades | `F11` / `Alt+Enter` |
| Terminal aqui / configurações | `F4` / `Ctrl+,` |

[Todos os atalhos](docs/shortcuts.md).

## Desempenho

O Cajonera é escrito em Rust sobre o [Rune](https://github.com/anomalyco/rune), sem navegador embutido. Pastas grandes são carregadas aos poucos, as visualizações só desenham o que está visível e os caches e processos auxiliares liberam memória assim que ficam ociosos.

**Inicialização, memória e busca** · Windows 11 x64 · Ryzen 7 7800X3D · RTX 4080 SUPER · SSD NVMe

| Medida | Resultado |
| :--- | ---: |
| Primeiro quadro (mediana, 6 inicializações) | **0,23 s** |
| Memória ao iniciar (2 processos simultâneos, WS privada) | **117,7 MiB** (~59 MiB cada) |
| Rolagem por 600 fotos (pico → repouso, WS privada) | **102 MiB** → **68,4 MiB** |
| Pasta com 50.000 itens (WS privada) | **100 MiB** |
| Busca global `Ctrl+P` (4,26 M entradas, aquecido / após liberação) | **7,4 ms** / **20,3 ms** |
| CPU em repouso | **0,1%** de um núcleo |

O índice de busca carrega sob demanda e libera seus segmentos 10 s após fechar o `Ctrl+P`, miniaturas fora da tela são limitadas a 16 MiB durante a rolagem e liberadas em repouso, e processos de pré-visualização só iniciam quando necessários.

**Operações em massa e pastas grandes** · Windows 11 x64 · Microsoft Defender · cache aquecido

| Operação | Cajonera | Comparação |
| :--- | ---: | :--- |
| Copiar 20.011 arquivos (154 MB) para outra pasta | **3,79 s** | Arke 0.14: 7,1 s · Explorador de Arquivos: 41,6 s |
| Enviar uma pasta com 20.011 arquivos para a Lixeira | **0,24 s** | Arke 0.14: 0,1 s · Explorador de Arquivos: 1,5 s |
| Excluir permanentemente 20.011 arquivos (`Shift+Del`) | **0,96 s** | Arke 0.14: 1,1 s · Explorador de Arquivos: 9,1 s |
| Mover 20.000 arquivos vazios no mesmo disco | **4,17 s** | Arke 0.14: 7,0 s · Explorador de Arquivos: 19,9 s |
| Extrair 10.019 arquivos de um ZIP | **5,45 s** | Arke 0.14: 20,8 s · Explorador de Arquivos: 27,7 s |
| Listar e ordenar 100.000 arquivos (mesmo PC e pasta) | **69,9 ms** | Arke 0.15.2 (`--bench list`): 150,8 ms |

A listagem e ordenação de 100.000 arquivos foi medida lado a lado neste mesmo PC (`65,4 ms` + `4,5 ms` contra `68,9 ms` + `81,9 ms`); os demais valores de referência de Arke e Explorador de Arquivos vêm da tabela publicada pelo Arke no Windows 11 com Microsoft Defender. O notebook de referência (HP Pavilion 15) ainda não foi medido. [Método e detalhes](docs/performance.md).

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

## Documentação e privacidade

O Cajonera não tem contas nem telemetria. Configurações, sessão e miniaturas ficam no seu computador, e os arquivos excluídos vão para a lixeira do sistema. `Ctrl+P` mantém localmente um índice dos nomes de arquivos e pastas, nunca do conteúdo.

[Instalação](docs/install.md) · [Compilação](docs/build.md) · [Recursos](docs/features.md) · [Arquitetura](docs/architecture.md) · [Design](docs/design.md) · [Desempenho](docs/performance.md) · [Licença MIT](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
