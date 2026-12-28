/**
 * Messages that Rust writes in English: errors, warnings and screen reader announcements. Each key is the
 * literal from `src-tauri/src`, and scripts/check-persistent-read-files.mjs fails when one no longer exists.
 * `{err}` and `{error}` can hold another message from this list. Unlisted messages stay in English.
 */
export const rustPtBR: Record<string, string> = {
  // Announcements
  "Switched to {}": "{} selecionado",
  "Opened Home": "Início aberto",
  "Moved {app_name} to position {}": "{app_name} movido para a posição {}",
  "Removed {}": "{} removido",
  "Added {name}": "{name} adicionado",
  "Updated {name}": "{name} atualizado",
  "Reordered sidebar apps": "Apps da barra lateral reordenados",
  "Reset sidebar to default apps": "Barra lateral restaurada para os apps padrão",
  "Reset {} to home page": "{} voltou à página inicial",
  "Reloading {}": "Recarregando {}",
  "Opened a new tab in {}": "Nova aba aberta em {}",
  "Closed a tab in {}": "Aba fechada em {}",
  "This website already has {MAX_TABS_PER_SITE} open tabs.": "Este site já tem {MAX_TABS_PER_SITE} abas abertas.",
  "Tab not found.": "Aba não encontrada.",
  "Keep-alive enabled for {name}": "Sempre ativo ligado para {name}",
  "Keep-alive disabled for {name}": "Sempre ativo desligado para {name}",
  "Copied URL for {}": "URL de {} copiada",
  "Opened {} in browser": "{} aberto no navegador",
  "Could not open {} in browser: {error}": "Não foi possível abrir {} no navegador: {error}",
  "Only http:// and https:// links can open in the browser.":
    "Só links http:// e https:// podem ser abertos no navegador.",
  "Only https:// links can open in the browser.": "Só links https:// podem ser abertos no navegador.",
  "Windows could not open the link (code {code}).": "O Windows não conseguiu abrir o link (código {code}).",
  "Could not run xdg-open: {error}": "Não foi possível executar o xdg-open: {error}",
  "Put {} to sleep": "{} está hibernando",
  "Recovered {} after WebView crash (log saved)":
    "{} recuperado após uma falha do WebView (registro salvo)",
  "{} keeps crashing and was closed. Reload it to try again.":
    "{} continua falhando e foi fechado. Recarregue para tentar de novo.",

  // Settings
  Unauthorized: "Não autorizado",
  "Settings are closed.": "As configurações estão fechadas.",
  "Editor is closed.": "O editor está fechado.",
  "Unsupported language.": "Idioma não compatível.",
  "Use a color in #RRGGBB format.": "Use uma cor no formato #RRGGBB.",
  "Could not save settings: {error}": "Não foi possível salvar as configurações: {error}",
  "Could not save the color: {error}": "Não foi possível salvar a cor: {error}",
  "Could not save the language: {error}": "Não foi possível salvar o idioma: {error}",
  "Could not read Windows startup: {error}":
    "Não foi possível ler a inicialização do Windows: {error}",
  "Could not change Windows startup: {error}":
    "Não foi possível alterar a inicialização do Windows: {error}",
  "Windows startup state is unavailable.": "O estado da inicialização do Windows não está disponível.",
  "Could not read the autostart entry: {error}":
    "Não foi possível ler a inicialização automática: {error}",
  "Could not change the autostart entry: {error}":
    "Não foi possível alterar a inicialização automática: {error}",
  "The executable path cannot be used for autostart.":
    "O caminho do executável não pode ser usado na inicialização automática.",
  "Could not find the autostart folder.": "Não foi possível localizar a pasta de inicialização automática.",
  "Could not find the LOA Dock executable.": "Não foi possível localizar o executável do LOA Dock.",
  "The global hotkey is only available on Windows.": "O atalho global só está disponível no Windows.",
  "The executable path cannot be used for Windows startup.":
    "O caminho do executável não pode ser usado na inicialização do Windows.",
  "The executable path is not valid Unicode.": "O caminho do executável não é Unicode válido.",
  "Invalid global hotkey: {error}.": "Atalho global inválido: {error}.",
  "expected Ctrl, Alt, Shift or Win before the key": "use Ctrl, Alt, Shift ou Win antes da tecla",
  "duplicate modifier": "modificador repetido",
  "at least one modifier is required": "é necessário pelo menos um modificador",
  "unsupported key": "tecla não compatível",
  "Global hotkey is already in use.": "O atalho global já está em uso.",
  "Could not register global hotkey: {error}": "Não foi possível registrar o atalho global: {error}",
  "Could not create global hotkey window: {}": "Não foi possível criar a janela do atalho global: {}",
  "Could not start global hotkey thread: {error}": "Não foi possível iniciar o atalho global: {error}",
  "Global hotkey thread exited: {error}": "O atalho global foi encerrado: {error}",
  "Could not stop the previous global hotkey: {error}":
    "Não foi possível desativar o atalho global anterior: {error}",

  // Website editor
  "Website URL is required.": "A URL do site é obrigatória.",
  "Enter a valid website URL.": "Digite uma URL de site válida.",
  "Only http:// and https:// websites are allowed.": "Só são permitidos sites http:// e https://.",
  "URL must include a valid domain.": "A URL precisa incluir um domínio válido.",
  "Enter a valid domain name.": "Digite um nome de domínio válido.",
  "Name must be 80 characters or fewer.": "O nome deve ter no máximo 80 caracteres.",
  "Custom CSS must be 64 KB or smaller.": "O CSS personalizado deve ter no máximo 64 KB.",
  "At least one website must remain in the sidebar.":
    "É preciso manter pelo menos um site na barra lateral.",
  "Website not found.": "Site não encontrado.",
  "Website to edit no longer exists.": "O site que você está editando não existe mais.",
  "Editor context changed.": "O conteúdo do editor mudou.",
  "Use Link File to select each file before saving.": "Vincule cada arquivo antes de salvar.",

  // Icons
  "Icon fetch task failed.": "Falha ao buscar o ícone.",
  "Icon upload task failed.": "Falha ao enviar o ícone.",
  "Failed to build icon preview URL.": "Falha ao gerar a prévia do ícone.",
  "Expected binary image data.": "Os dados da imagem são inválidos.",
  "Image must be 2 MB or smaller.": "A imagem deve ter no máximo 2 MB.",
  "Selected image file is empty.": "O arquivo de imagem selecionado está vazio.",
  "Only PNG and JPEG images are supported.": "Só são aceitas imagens PNG e JPEG.",
  "Could not create custom-icons directory.": "Não foi possível criar a pasta custom-icons.",
  "Failed to create icon file.": "Falha ao criar o arquivo do ícone.",
  "Failed to write icon file.": "Falha ao gravar o arquivo do ícone.",
  "Only http and https URLs are allowed.": "Só são permitidas URLs http e https.",
  "URL must include a valid host.": "A URL precisa incluir um host válido.",
  "Could not resolve website host.": "Não foi possível localizar o endereço do site.",
  "Host resolved to no addresses.": "O site não tem nenhum endereço.",
  "Refusing to fetch from a private or local network address.":
    "Não é permitido buscar em endereços de rede privada ou local.",
  "Redirect missing Location header.": "O redirecionamento não informa o destino.",
  "Invalid redirect URL.": "URL de redirecionamento inválida.",
  "Too many redirects.": "Redirecionamentos demais.",
  "HTTP status {status}": "Status HTTP {status}",
  "No compatible PNG/JPEG/ICO/WebP favicon found on this site.":
    "Nenhum ícone PNG/JPEG/ICO/WebP compatível foi encontrado neste site.",

  // Network
  "Could not open HTTP session.": "Não foi possível abrir a sessão HTTP.",
  "Could not set HTTP timeouts.": "Não foi possível definir os tempos limite HTTP.",
  "Missing host in URL.": "A URL não tem um host.",
  "Could not connect to host.": "Não foi possível conectar ao host.",
  "Could not create HTTP request.": "Não foi possível criar a solicitação HTTP.",
  "Could not disable automatic HTTP redirects.":
    "Não foi possível desativar os redirecionamentos HTTP automáticos.",
  "Failed to send HTTP request.": "Falha ao enviar a solicitação HTTP.",
  "No HTTP response received.": "Nenhuma resposta HTTP recebida.",

  // LOA Logs
  "Open https://neria.lol for editing before linking a file.":
    "Abra https://neria.lol para edição antes de vincular um arquivo.",
  "Failed to link LOA Logs database.": "Falha ao vincular os logs do LOA Logs.",
  "Maximum of 8 persistent read-only files reached.":
    "O limite de 8 arquivos somente leitura foi atingido.",
  "Persistent file linking is only supported on Windows.": "Vincular arquivos só funciona no Windows.",
  "Cannot auto-link LOA Logs encounters.db because %LOCALAPPDATA% and %USERPROFILE%\\NeriaData are on different drives. Use + Link File... to pick a file on the same drive.":
    "Não foi possível vincular o encounters.db do LOA Logs porque %LOCALAPPDATA% e %USERPROFILE%\\NeriaData estão em unidades diferentes.",
  "LOA Logs encounters.db was not found at %LOCALAPPDATA%\\LOA Logs\\encounters.db.":
    "O encounters.db do LOA Logs não foi encontrado em %LOCALAPPDATA%\\LOA Logs\\encounters.db.",
  "LOA Logs encounters.db cannot be a symlink or reparse point.":
    "O encounters.db do LOA Logs não pode ser um link simbólico ou ponto de nova análise.",
  "LOA Logs encounters.db is not a regular file.": "O encounters.db do LOA Logs não é um arquivo comum.",
  "LOA Logs folder cannot be a symlink or reparse point.":
    "A pasta do LOA Logs não pode ser um link simbólico ou ponto de nova análise.",
  "NeriaData folder cannot be a symlink or reparse point.":
    "A pasta NeriaData não pode ser um link simbólico ou ponto de nova análise.",
  "NeriaData exists and is not a folder.": "NeriaData existe e não é uma pasta.",
  "NeriaData\\encounters.db cannot be a symlink or reparse point.":
    "NeriaData\\encounters.db não pode ser um link simbólico ou ponto de nova análise.",
  "NeriaData\\encounters.db exists and is not a regular file.":
    "NeriaData\\encounters.db existe e não é um arquivo comum.",
  "NeriaData\\encounters.db could not be verified as a regular file.":
    "Não foi possível confirmar que NeriaData\\encounters.db é um arquivo comum.",
  "path is a reparse point": "o caminho é um ponto de nova análise",
  "Could not determine %USERPROFILE%\\NeriaData\\encounters.db.":
    "Não foi possível determinar %USERPROFILE%\\NeriaData\\encounters.db.",
  "Could not determine %USERPROFILE%\\NeriaData folder.":
    "Não foi possível determinar a pasta %USERPROFILE%\\NeriaData.",
  "Could not access LOA Logs encounters.db: {err}":
    "Não foi possível acessar o encounters.db do LOA Logs: {err}",
  "Could not access LOA Logs folder: {err}": "Não foi possível acessar a pasta do LOA Logs: {err}",
  "Could not create NeriaData folder: {err}": "Não foi possível criar a pasta NeriaData: {err}",
  "Could not access NeriaData folder: {err}": "Não foi possível acessar a pasta NeriaData: {err}",
  "Could not inspect LOA Logs encounters.db: {err}":
    "Não foi possível verificar o encounters.db do LOA Logs: {err}",
  "Could not inspect NeriaData\\encounters.db: {err}":
    "Não foi possível verificar NeriaData\\encounters.db: {err}",
  "Could not access NeriaData\\encounters.db: {err}":
    "Não foi possível acessar NeriaData\\encounters.db: {err}",
  "Could not create NeriaData\\encounters.db link: {err}":
    "Não foi possível criar o link NeriaData\\encounters.db: {err}",
  "Could not replace stale NeriaData\\encounters.db: {err}":
    "Não foi possível substituir o NeriaData\\encounters.db antigo: {err}",

  // Updates
  "Already up to date (v{})": "Você já está na versão mais recente (v{})",
  "Updating to v{}...": "Atualizando para a v{}...",
  "Opened GitHub release page to download the update.":
    "A página da versão no GitHub foi aberta para baixar a atualização.",
  "Update check task failed.": "Falha na verificação de atualizações.",
  "Update download task failed.": "Falha no download da atualização.",
  "Release does not contain exactly one LOA Dock installer; opening GitHub release page instead.":
    "A versão não contém exatamente um instalador do LOA Dock; abrindo a página da versão no GitHub.",
  "Release does not contain exactly one trusted signature for the installer; opening GitHub release page instead.":
    "A versão não contém exatamente uma assinatura confiável do instalador; abrindo a página da versão no GitHub.",
  "This build has no release signing public key. Use an official LOA Dock build or rebuild with LOA_DOCK_UPDATE_PUBKEY.":
    "Esta compilação não tem a chave pública de assinatura. Use uma versão oficial do LOA Dock ou recompile com LOA_DOCK_UPDATE_PUBKEY.",
  "This build has an invalid release signing public key. Use an official LOA Dock build or rebuild with a valid LOA_DOCK_UPDATE_PUBKEY.":
    "A chave pública de assinatura desta compilação é inválida. Use uma versão oficial do LOA Dock ou recompile com uma LOA_DOCK_UPDATE_PUBKEY válida.",
  "The installer signature must be a 128-digit hex Ed25519 signature.":
    "A assinatura do instalador deve ser uma assinatura Ed25519 de 128 dígitos hexadecimais.",
  "The installer signature does not verify with the pinned release key. Use a correctly signed LOA Dock release.":
    "A assinatura do instalador não corresponde à chave oficial. Use uma versão do LOA Dock assinada corretamente.",
  "GitHub returned an unexpected release response.": "O GitHub retornou uma resposta inesperada.",
  "Invalid GitHub API URL.": "URL da API do GitHub inválida.",
  "Invalid download URL.": "URL de download inválida.",
  "Invalid signature URL.": "URL da assinatura inválida.",
  "Refused update from untrusted host.": "Atualização de um host não confiável recusada.",
  "Could not download the installer signature: {e}":
    "Não foi possível baixar a assinatura do instalador: {e}",
  "Downloaded file is not a valid Windows executable.":
    "O arquivo baixado não é um executável válido do Windows.",
  "Could not write the update installer: {e}": "Não foi possível gravar o instalador da atualização: {e}",
  "Failed to launch the update installer: {e}": "Falha ao iniciar o instalador da atualização: {e}",
  "Self-update is disabled for {}.": "A atualização automática está desativada para {}.",
  "LOA Dock is not running from an AppImage it can replace; opening GitHub release page instead.":
    "O LOA Dock não está rodando de um AppImage que ele possa substituir; abrindo a página da versão no GitHub.",
  "Downloaded file is not a valid AppImage.": "O arquivo baixado não é um AppImage válido.",
  "The update is installed, but LOA Dock could not restart: {e}":
    "A atualização foi instalada, mas o LOA Dock não conseguiu reiniciar: {e}",
  "Blocked redirect to untrusted host.": "Redirecionamento para um host não confiável bloqueado.",
  "Could not reach GitHub (check your internet connection).":
    "Não foi possível acessar o GitHub (verifique sua conexão com a internet).",
  "No response received from GitHub.": "O GitHub não respondeu.",
  "Invalid redirect URL from GitHub.": "O GitHub enviou uma URL de redirecionamento inválida.",
  "GitHub redirect missing Location header.": "O redirecionamento do GitHub não informa o destino.",
  "GitHub returned HTTP {status}.": "O GitHub retornou HTTP {status}.",
  "Connection dropped while downloading from GitHub.": "A conexão caiu durante o download do GitHub.",
  "Download exceeded maximum allowed size.": "O download passou do tamanho máximo permitido.",
  "Failed while reading response from GitHub.": "Falha ao ler a resposta do GitHub.",
  "GitHub response ended unexpectedly.": "A resposta do GitHub terminou antes do esperado.",
  "Too many redirects while contacting GitHub.": "Redirecionamentos demais ao acessar o GitHub.",
};
