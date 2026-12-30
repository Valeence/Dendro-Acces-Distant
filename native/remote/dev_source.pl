# Run over the existing SSH session. No working tree file is executed or
# changed. The host supplies the exclusions as part of this fixed script.
use strict;
use warnings;
use Fcntl qw(O_RDONLY O_NOFOLLOW O_NONBLOCK :mode);
use Errno qw(ENOENT);
use Time::HiRes qw(lstat stat);

my %skip = map { $_ => 1 } qw(__SKIP__);
my %ext = map { $_ => 1 } qw(__EXT__);
my %dot = map { $_ => 1 } qw(__DOT__);
my %specific = map { $_ => 1 } qw(__EXACT__);
my %secret = map { $_ => 1 } qw(__SECRET__);

sub wanted {
    my $name = lc shift;
    return 0 if $specific{$name};
    return 0 if $name =~ m{^(public/ocr|src-tauri/gen|macos/dendroscreen/build)(?:/|$)};
    return 0 if $name =~ m{^signing/} && $name ne 'signing/update-key.hex' && $name ne 'signing/authenticode.sha256';
    for (split '/', $name) {
        return 0 if $skip{$_} || (m{^\.} && !$dot{$_});
        return 0 if /[.]([^.]+)$/ && $ext{$1};
        return 0 if /^([^.]+)(?:\.|$)/ && $secret{$1};
    }
    return 1;
}

# Return a stable identity including fractional modification times. Reject
# a symlink anywhere on the path (O_NOFOLLOW also protects the final open).
sub snapshot {
    open(my $git, '-|', '/usr/bin/git', '-c', 'core.fsmonitor=false',
         '-c', 'core.hooksPath=/dev/null', 'ls-files', '-z', '--cached',
         '--others', '--exclude-standard', '--') or exit 42;
    binmode $git;
    local $/ = "\0";
    my %tree;
    my ($count, $bytes) = (0, 0);
    ENTRY: while (defined(my $name = <$git>)) {
        chomp $name;
        exit 43 if $name =~ m{(?:^|/)(?:[.]{0,2})(?:/|$)};
        next unless wanted($name);
        exit 45 if length($name) > 512 || ++$count > 4096;
        exit 46 if exists $tree{$name};
        my @parts = split '/', $name;
        my $file = pop @parts;
        my $path = '';
        for my $part (@parts) {
            $path .= $part;
            my @m = lstat($path);
            next ENTRY if !@m && $! == ENOENT;
            exit 43 unless @m && S_ISDIR($m[2]);
            $path .= '/';
        }
        my @m = lstat($name);
        # A tracked path removed from the working tree is a deletion.
        next if !@m && $! == ENOENT;
        exit 43 unless @m && S_ISREG($m[2]) && $m[3] == 1;
        exit 45 if $m[7] > 33554432 || ($bytes += $m[7]) > 125829120;
        $tree{$name} = join ':', @m[0,1,7,9,10];
    }
    close $git or exit 42;
    return \%tree;
}

binmode STDOUT;
chdir $ENV{HOME} or exit 41;
for my $root ('Developer', 'Dendro-App') {
    exit 41 if -l $root;
    chdir $root or exit 41;
}
exit 41 if -l '.git' || !-d '.git';
$ENV{GIT_OPTIONAL_LOCKS} = '0';
my $tree = snapshot();
exit 41 unless exists $tree->{'package.json'} && exists $tree->{'src-tauri/Cargo.toml'};
print "DendroSources/1\n";
for my $name (sort keys %$tree) {
    sysopen(my $in, $name, O_RDONLY | O_NOFOLLOW | O_NONBLOCK) or exit 44;
    binmode $in;
    my @m = stat($in);
    exit 44 unless @m && S_ISREG($m[2]) && $m[3] == 1 && join(':', @m[0,1,7,9,10]) eq $tree->{$name};
    my $left = $m[7];
    print pack('NN', length($name), $left), $name;
    while ($left > 0) {
        my $n = sysread($in, my $buffer, $left > 65536 ? 65536 : $left);
        exit 44 unless $n;
        print $buffer;
        $left -= $n;
    }
    close $in or exit 44;
}
my $again = snapshot();
exit 44 if scalar keys %$again != scalar keys %$tree;
for my $name (keys %$tree) {
    exit 44 unless exists $again->{$name} && $again->{$name} eq $tree->{$name};
}
print pack('NN', 0, 0);
close STDOUT or exit 44;
