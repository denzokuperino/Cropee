# Run in PowerShell 7 with Rust, the Windows SDK and FFmpeg on PATH.
$ErrorActionPreference='Stop'
$fixtures=Join-Path -Path $PSScriptRoot -ChildPath ('target\fixtures-'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $fixtures -Force | Out-Null
$oldTestDir=$env:CROPEE_TEST_DIR
Push-Location -LiteralPath $PSScriptRoot
try {
    $env:CROPEE_TEST_DIR=$fixtures
    $clip=Join-Path $fixtures 'Видео • тест 01.mp4'
    ffmpeg -v error -nostdin -f lavfi -i 'testsrc2=duration=8:size=854x480:rate=30' -f lavfi -i 'sine=frequency=330:sample_rate=48000:duration=8' -c:v libx264 -preset veryfast -crf 21 -c:a aac $clip
    if ($LASTEXITCODE -ne 0) {throw 'Failed to generate sample'}
    ffmpeg -v error -nostdin -i $clip -map 0:v:0 -an -c copy (Join-Path $fixtures 'silent.mov')
    if ($LASTEXITCODE -ne 0) {throw 'Failed to generate silent clip'}
    ffmpeg -v error -nostdin -display_rotation 90 -i $clip -map 0:v:0 -an -c copy (Join-Path $fixtures 'portrait.mov')
    if ($LASTEXITCODE -ne 0) {throw 'Failed to generate rotated clip'}
    $wav=Join-Path $fixtures 'Звуковой тест.wav'
    ffmpeg -v error -nostdin -f lavfi -i 'aevalsrc=0.34*sin(2*PI*330*t)*abs(sin(3*t))*(0.7+0.3*cos(55*t))|0.18*sin(2*PI*650*t)*abs(cos(5*t)):s=48000:d=8' -c:a pcm_s24le $wav
    if ($LASTEXITCODE -ne 0){throw 'Failed to generate audio'}
    ffmpeg -v error -nostdin -i $wav -c:a libmp3lame -q:a 1 (Join-Path $fixtures 'Звуковой тест.mp3')
    if ($LASTEXITCODE -ne 0){throw 'Failed to generate MP3'}
    ffmpeg -v error -nostdin -f lavfi -i 'anullsrc=r=48000:cl=mono:d=2' -c:a pcm_s16le (Join-Path $fixtures 'silence.wav')
    if ($LASTEXITCODE -ne 0){throw 'Failed to generate silence'}
    cargo test --locked --release -- --include-ignored
    if ($LASTEXITCODE -ne 0){throw 'Tests failed'}
} finally {
    $env:CROPEE_TEST_DIR=$oldTestDir
    Pop-Location
}

