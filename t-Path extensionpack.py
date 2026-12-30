[1mdiff --git a/.github/workflows/release.yml b/.github/workflows/release.yml[m
[1mindex ddc316b..238621b 100644[m
[1m--- a/.github/workflows/release.yml[m
[1m+++ b/.github/workflows/release.yml[m
[36m@@ -13,6 +13,7 @@[m [mon:[m
       - Cargo.toml[m
       - crates/rune/**[m
       - crates/bloodlust/Cargo.toml[m
[32m+[m[32m      - extension/**[m
       - packaging/**[m
       - xtask/src/core.rs[m
       - xtask/src/package/**[m
[36m@@ -138,6 +139,30 @@[m [mjobs:[m
         if: github.event_name == 'pull_request'[m
         with:[m
           cache-on-failure: true[m
[32m+[m[32m      - name: Bundle Windows media tools (ffmpeg, ffprobe, yt-dlp)[m
[32m+[m[32m        if: runner.os == 'Windows'[m
[32m+[m[32m        shell: pwsh[m
[32m+[m[32m        run: |[m
[32m+[m[32m          $ErrorActionPreference = 'Stop'[m
[32m+[m[32m          $tools = Join-Path $env:RUNNER_TEMP 'windows-tools'[m
[32m+[m[32m          $stage = Join-Path $env:RUNNER_TEMP 'ffmpeg-stage'[m
[32m+[m[32m          New-Item -ItemType Directory -Force $tools, $stage | Out-Null[m
[32m+[m
[32m+[m[32m          $ytdlpUrl = 'https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe'[m
[32m+[m[32m          Invoke-WebRequest $ytdlpUrl -OutFile "$tools\yt-dlp.exe" -MaximumRetryCount 5 -RetryIntervalSec 10[m
[32m+[m
[32m+[m[32m          $ffmpegUrl = 'https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip'[m
[32m+[m[32m          $ffmpegZip = Join-Path $stage 'ffmpeg.zip'[m
[32m+[m[32m          Invoke-WebRequest $ffmpegUrl -OutFile $ffmpegZip -MaximumRetryCount 5 -RetryIntervalSec 10[m
[32m+[m[32m          Expand-Archive -Path $ffmpegZip -DestinationPath $stage -Force[m
[32m+[m
[32m+[m[32m          foreach ($bin in @('ffmpeg.exe', 'ffprobe.exe')) {[m
[32m+[m[32m            $found = Get-ChildItem -Path $stage -Recurse -Filter $bin | Select-Object -First 1[m
[32m+[m[32m            if (-not $found) { throw "$bin not found in FFmpeg archive" }[m
[32m+[m[32m            Copy-Item $found.FullName (Join-Path $tools $bin) -Force[m
[32m+[m[32m          }[m
[32m+[m
[32m+[m[32m          "BLOODLUST_WINDOWS_TOOLS=$tools" | Out-File $env:GITHUB_ENV -Append -Encoding utf8[m
       - name: Build[m
         run: cargo xtask package[m
       - uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2[m
[36m@@ -165,12 +190,13 @@[m [mjobs:[m
       - uses: actions/download-artifact@9000827ccba6bdab643e8b6fd33ac0654aef8333 # v8.0.2[m
         with:[m
           path: parts[m
[31m-      - name: Build the Windows packages[m
[32m+[m[32m      - name: Build the Windows packages and store extensions[m
         run: |[m
           cargo xtask package windows-installers parts/programs-windows[m
           mkdir release[m
           mv target/dist/* parts/packages-*/* release/[m
           cargo xtask release release[m
[32m+[m[32m          python3 extension/pack.py release[m
       - uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # v7.0.2[m
         with:[m
           name: release[m
[36m@@ -256,3 +282,45 @@[m [mjobs:[m
           gh release create "$GITHUB_REF_NAME" --draft --verify-tag \[m
             --title "BloodLust ${GITHUB_REF_NAME#v}" --notes-file notes.md release/*[m
           gh release edit "$GITHUB_REF_NAME" --draft=false --latest[m
[32m+[m
[32m+[m[32m  publish-extensions:[m
[32m+[m[32m    name: Publish browser extensions[m
[32m+[m[32m    needs: publish[m
[32m+[m[32m    if: ${{ !cancelled() && github.event_name == 'push' && needs.publish.result == 'success' }}[m
[32m+[m[32m    runs-on: ubuntu-24.04[m
[32m+[m[32m    timeout-minutes: 15[m
[32m+[m[32m    steps:[m
[32m+[m[32m      - uses: actions/download-artifact@9000827ccba6bdab643e8b6fd33ac0654aef8333 # v8.0.2[m
[32m+[m[32m        with:[m
[32m+[m[32m          name: release[m
[32m+[m[32m          path: release[m
[32m+[m[32m      - name: Publish to Chrome Web Store[m
[32m+[m[32m        env:[m
[32m+[m[32m          EXTENSION_ID: ${{ secrets.CWS_EXTENSION_ID }}[m
[32m+[m[32m          CLIENT_ID: ${{ secrets.CWS_CLIENT_ID }}[m
[32m+[m[32m          CLIENT_SECRET: ${{ secrets.CWS_CLIENT_SECRET }}[m
[32m+[m[32m          REFRESH_TOKEN: ${{ secrets.CWS_REFRESH_TOKEN }}[m
[32m+[m[32m        run: |[m
[32m+[m[32m          if [ -z "$EXTENSION_ID" ] || [ -z "$CLIENT_ID" ] || [ -z "$CLIENT_SECRET" ] || [ -z "$REFRESH_TOKEN" ]; then[m
[32m+[m[32m            echo "::notice::Chrome Web Store secrets not configured; skipping."[m
[32m+[m[32m            exit 0[m
[32m+[m[32m          fi[m
[32m+[m[32m          npx --yes chrome-webstore-upload-cli upload \[m
[32m+[m[32m            --source release/browser-extension-chromium.zip \[m
[32m+[m[32m            --auto-publish[m
[32m+[m[32m      - name: Publish to Firefox Add-ons (AMO)[m
[32m+[m[32m        env:[m
[32m+[m[32m          WEB_EXT_API_KEY: ${{ secrets.AMO_JWT_ISSUER }}[m
[32m+[m[32m          WEB_EXT_API_SECRET: ${{ secrets.AMO_JWT_SECRET }}[m
[32m+[m[32m        run: |[m
[32m+[m[32m          if [ -z "$WEB_EXT_API_KEY" ] || [ -z "$WEB_EXT_API_SECRET" ]; then[m
[32m+[m[32m            echo "::notice::Firefox AMO secrets not configured; skipping."[m
[32m+[m[32m            exit 0[m
[32m+[m[32m          fi[m
[32m+[m[32m          mkdir -p ext-firefox[m
[32m+[m[32m          unzip -q release/browser-extension-firefox.zip -d ext-firefox[m
[32m+[m[32m          npx --yes web-ext sign \[m
[32m+[m[32m            --channel=listed \[m
[32m+[m[32m            --source-dir=ext-firefox \[m
[32m+[m[32m            --artifacts-dir=amo-out \[m
[32m+[m[32m            --approval-timeout=0[m
\ No newline at end of file[m
