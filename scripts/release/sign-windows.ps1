param([Parameter(Mandatory)][string] $Path)
$ErrorActionPreference = 'Stop'
$certificate = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new(
    [Convert]::FromBase64String($env:WINDOWS_CERTIFICATE),
    $env:WINDOWS_CERTIFICATE_PASSWORD
)
try {
    $signature = Set-AuthenticodeSignature -FilePath $Path -Certificate $certificate -HashAlgorithm SHA256 -TimestampServer 'http://timestamp.digicert.com'
    if ($signature.Status -ne 'Valid') {
        throw "Authenticode signing failed for $Path ($($signature.Status))"
    }
} finally {
    $certificate.Dispose()
}
