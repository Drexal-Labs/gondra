class Gondra < Formula
  desc "Schema-first PostgreSQL toolkit for Go"
  homepage "https://github.com/Drexal-Labs/gondra"
  version "0.2.0"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/Drexal-Labs/gondra/releases/download/v0.2.0/gondra-v0.2.0-aarch64-apple-darwin.tar.gz"
      sha256 "829e70ef7c607bdde529bee60df693cbedb68b8b830d8253e5bcfb7d3aff0718"
    else
      url "https://github.com/Drexal-Labs/gondra/releases/download/v0.2.0/gondra-v0.2.0-x86_64-apple-darwin.tar.gz"
      sha256 "f475d24d66831aced6a299a20be12e9e89021a58a52d5150485b9f147b88a479"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/Drexal-Labs/gondra/releases/download/v0.2.0/gondra-v0.2.0-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "563788e3475a2cb26194370bdc6b54b0d953c851bdf267206751e53fab8f7782"
    else
      url "https://github.com/Drexal-Labs/gondra/releases/download/v0.2.0/gondra-v0.2.0-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "4a3f1f553d1f1d49094fac903695a4335c947fb8e1346c9838fb53606d9aedd9"
    end
  end

  def install
    bin.install "gondra"
  end

  test do
    assert_equal "gondra #{version}", shell_output("#{bin}/gondra --version").strip
  end
end
