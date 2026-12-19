{ pkgs }:
{
  mcbtodo = pkgs.callPackage ../package.nix {
    src = ../../..;
  };
}
