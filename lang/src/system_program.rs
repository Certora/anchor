use crate::prelude::*;
use solana_program::pubkey::Pubkey;

pub use solana_program::system_program::ID;

/// The System Program's effect on the accounts, applied in place of the CPI.
///
/// Only the `certora` feature compiles this in. The runtime rejects a program that writes to
/// accounts it does not own, so a program built with it cannot run on chain.
///
/// The Certora Prover does not execute other programs, so a CPI to the System Program would
/// leave every account as it was. These functions make the change the System Program makes,
/// and fail where it fails, leaving the accounts unchanged. They accept more than the chain
/// does, because these conditions are not checked:
/// - the accounts sign, directly or through PDA signer seeds;
/// - the accounts are writable, and the System Program is among the caller's accounts;
/// - the data of an account passed to `assign` is all zeros.
///
/// On chain a failed CPI aborts the transaction. Here the caller receives an `Err`, and what it
/// changed before the call stays changed.
#[cfg(feature = "certora")]
mod model {
    use crate::prelude::*;
    use crate::solana_program::program_error::ProgramError;

    /// `solana_system_interface::MAX_PERMITTED_DATA_LENGTH`.
    const MAX_PERMITTED_DATA_LENGTH: u64 = 10 * 1024 * 1024;

    /// `SystemError`'s codes. A failure the runtime reports has no `ProgramError` equivalent, so
    /// those return the nearest one.
    const ACCOUNT_ALREADY_IN_USE: u32 = 0;
    const RESULT_WITH_NEGATIVE_LAMPORTS: u32 = 1;
    const INVALID_ACCOUNT_DATA_LENGTH: u32 = 3;

    #[inline(always)]
    fn system_error(code: u32) -> Error {
        ProgramError::Custom(code).into()
    }

    #[inline(always)]
    fn is_system_owned(account: &AccountInfo) -> bool {
        account.owner == &super::ID
    }

    /// The runtime lets only an account's owner debit it, so ownership matters only when
    /// lamports move.
    #[inline(always)]
    fn check_debit(from: &AccountInfo, lamports: u64) -> Result<()> {
        if from.data_len() != 0 {
            return Err(ProgramError::InvalidArgument.into());
        }
        if from.lamports() < lamports {
            return Err(system_error(RESULT_WITH_NEGATIVE_LAMPORTS));
        }
        if lamports > 0 && !is_system_owned(from) {
            return Err(ProgramError::InvalidArgument.into());
        }
        Ok(())
    }

    #[inline(always)]
    fn move_lamports(from: &AccountInfo, to: &AccountInfo, lamports: u64) -> Result<()> {
        let from_after = from.lamports() - lamports;
        let to_after = to
            .lamports()
            .checked_add(lamports)
            .ok_or(ProgramError::InvalidArgument)?;
        **from.try_borrow_mut_lamports()? = from_after;
        **to.try_borrow_mut_lamports()? = to_after;
        Ok(())
    }

    /// Two `AccountInfo`s with one key are the same account on chain, but a harness may give
    /// them separate balances.
    #[inline(always)]
    pub fn transfer(from: &AccountInfo, to: &AccountInfo, lamports: u64) -> Result<()> {
        check_debit(from, lamports)?;
        if from.key == to.key {
            return Ok(());
        }
        move_lamports(from, to, lamports)
    }

    /// `realloc` also enforces the runtime's limit on how much a CPI may grow an account
    /// (`MAX_PERMITTED_DATA_INCREASE` over its length at entry), which is lower than
    /// `MAX_PERMITTED_DATA_LENGTH`.
    #[inline(always)]
    pub fn allocate(account: &AccountInfo, space: u64) -> Result<()> {
        if account.data_len() != 0 || !is_system_owned(account) {
            return Err(system_error(ACCOUNT_ALREADY_IN_USE));
        }
        if space > MAX_PERMITTED_DATA_LENGTH {
            return Err(system_error(INVALID_ACCOUNT_DATA_LENGTH));
        }
        account.realloc(space as usize, true)?;
        Ok(())
    }

    #[inline(always)]
    pub fn assign(account: &AccountInfo, owner: &Pubkey) -> Result<()> {
        if account.owner == owner {
            return Ok(());
        }
        if !is_system_owned(account) {
            return Err(ProgramError::IncorrectProgramId.into());
        }
        account.assign(owner);
        Ok(())
    }

    /// The System Program allocates, assigns, then transfers. The transfer's conditions are
    /// checked first here, so that a failure changes nothing.
    #[inline(always)]
    pub fn create_account(
        from: &AccountInfo,
        to: &AccountInfo,
        lamports: u64,
        space: u64,
        owner: &Pubkey,
    ) -> Result<()> {
        if to.lamports() > 0 {
            return Err(system_error(ACCOUNT_ALREADY_IN_USE));
        }
        check_debit(from, lamports)?;
        // The account would be paying for itself: it has no lamports, and `space` gives it data.
        if from.key == to.key && (lamports > 0 || space > 0) {
            return Err(ProgramError::InvalidArgument.into());
        }
        allocate(to, space)?;
        assign(to, owner)?;
        if lamports > 0 {
            move_lamports(from, to, lamports)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct System;

impl anchor_lang::Id for System {
    fn id() -> Pubkey {
        ID
    }
}

pub fn advance_nonce_account<'a, 'b, 'c, 'info>(
    ctx: CpiContext<'a, 'b, 'c, 'info, AdvanceNonceAccount<'info>>,
) -> Result<()> {
    let ix = crate::solana_program::system_instruction::advance_nonce_account(
        ctx.accounts.nonce.key,
        ctx.accounts.authorized.key,
    );
    crate::solana_program::program::invoke_signed(
        &ix,
        &[
            ctx.accounts.nonce,
            ctx.accounts.recent_blockhashes,
            ctx.accounts.authorized,
        ],
        ctx.signer_seeds,
    )
    .map_err(Into::into)
}

#[derive(Accounts)]
pub struct AdvanceNonceAccount<'info> {
    pub nonce: AccountInfo<'info>,
    pub authorized: AccountInfo<'info>,
    pub recent_blockhashes: AccountInfo<'info>,
}

pub fn allocate<'a, 'b, 'c, 'info>(
    ctx: CpiContext<'a, 'b, 'c, 'info, Allocate<'info>>,
    space: u64,
) -> Result<()> {
    #[cfg(feature = "certora")]
    {
        model::allocate(&ctx.accounts.account_to_allocate, space)
    }
    #[cfg(not(feature = "certora"))]
    {
        let ix = crate::solana_program::system_instruction::allocate(
            ctx.accounts.account_to_allocate.key,
            space,
        );
        crate::solana_program::program::invoke_signed(
            &ix,
            &[ctx.accounts.account_to_allocate],
            ctx.signer_seeds,
        )
        .map_err(Into::into)
    }
}

#[derive(Accounts)]
pub struct Allocate<'info> {
    pub account_to_allocate: AccountInfo<'info>,
}

pub fn allocate_with_seed<'a, 'b, 'c, 'info>(
    ctx: CpiContext<'a, 'b, 'c, 'info, AllocateWithSeed<'info>>,
    seed: &str,
    space: u64,
    owner: &Pubkey,
) -> Result<()> {
    let ix = crate::solana_program::system_instruction::allocate_with_seed(
        ctx.accounts.account_to_allocate.key,
        ctx.accounts.base.key,
        seed,
        space,
        owner,
    );
    crate::solana_program::program::invoke_signed(
        &ix,
        &[ctx.accounts.account_to_allocate, ctx.accounts.base],
        ctx.signer_seeds,
    )
    .map_err(Into::into)
}

#[derive(Accounts)]
pub struct AllocateWithSeed<'info> {
    pub account_to_allocate: AccountInfo<'info>,
    pub base: AccountInfo<'info>,
}

pub fn assign<'a, 'b, 'c, 'info>(
    ctx: CpiContext<'a, 'b, 'c, 'info, Assign<'info>>,
    owner: &Pubkey,
) -> Result<()> {
    #[cfg(feature = "certora")]
    {
        model::assign(&ctx.accounts.account_to_assign, owner)
    }
    #[cfg(not(feature = "certora"))]
    {
        let ix = crate::solana_program::system_instruction::assign(
            ctx.accounts.account_to_assign.key,
            owner,
        );
        crate::solana_program::program::invoke_signed(
            &ix,
            &[ctx.accounts.account_to_assign],
            ctx.signer_seeds,
        )
        .map_err(Into::into)
    }
}

#[derive(Accounts)]
pub struct Assign<'info> {
    pub account_to_assign: AccountInfo<'info>,
}

pub fn assign_with_seed<'a, 'b, 'c, 'info>(
    ctx: CpiContext<'a, 'b, 'c, 'info, AssignWithSeed<'info>>,
    seed: &str,
    owner: &Pubkey,
) -> Result<()> {
    let ix = crate::solana_program::system_instruction::assign_with_seed(
        ctx.accounts.account_to_assign.key,
        ctx.accounts.base.key,
        seed,
        owner,
    );
    crate::solana_program::program::invoke_signed(
        &ix,
        &[ctx.accounts.account_to_assign, ctx.accounts.base],
        ctx.signer_seeds,
    )
    .map_err(Into::into)
}

#[derive(Accounts)]
pub struct AssignWithSeed<'info> {
    pub account_to_assign: AccountInfo<'info>,
    pub base: AccountInfo<'info>,
}

pub fn authorize_nonce_account<'a, 'b, 'c, 'info>(
    ctx: CpiContext<'a, 'b, 'c, 'info, AuthorizeNonceAccount<'info>>,
    new_authority: &Pubkey,
) -> Result<()> {
    let ix = crate::solana_program::system_instruction::authorize_nonce_account(
        ctx.accounts.nonce.key,
        ctx.accounts.authorized.key,
        new_authority,
    );
    crate::solana_program::program::invoke_signed(
        &ix,
        &[ctx.accounts.nonce, ctx.accounts.authorized],
        ctx.signer_seeds,
    )
    .map_err(Into::into)
}

#[derive(Accounts)]
pub struct AuthorizeNonceAccount<'info> {
    pub nonce: AccountInfo<'info>,
    pub authorized: AccountInfo<'info>,
}

pub fn create_account<'a, 'b, 'c, 'info>(
    ctx: CpiContext<'a, 'b, 'c, 'info, CreateAccount<'info>>,
    lamports: u64,
    space: u64,
    owner: &Pubkey,
) -> Result<()> {
    #[cfg(feature = "certora")]
    {
        model::create_account(&ctx.accounts.from, &ctx.accounts.to, lamports, space, owner)
    }
    #[cfg(not(feature = "certora"))]
    {
        let ix = crate::solana_program::system_instruction::create_account(
            ctx.accounts.from.key,
            ctx.accounts.to.key,
            lamports,
            space,
            owner,
        );
        crate::solana_program::program::invoke_signed(
            &ix,
            &[ctx.accounts.from, ctx.accounts.to],
            ctx.signer_seeds,
        )
        .map_err(Into::into)
    }
}

#[derive(Accounts)]
pub struct CreateAccount<'info> {
    pub from: AccountInfo<'info>,
    pub to: AccountInfo<'info>,
}

pub fn create_account_with_seed<'a, 'b, 'c, 'info>(
    ctx: CpiContext<'a, 'b, 'c, 'info, CreateAccountWithSeed<'info>>,
    seed: &str,
    lamports: u64,
    space: u64,
    owner: &Pubkey,
) -> Result<()> {
    let ix = crate::solana_program::system_instruction::create_account_with_seed(
        ctx.accounts.from.key,
        ctx.accounts.to.key,
        ctx.accounts.base.key,
        seed,
        lamports,
        space,
        owner,
    );
    crate::solana_program::program::invoke_signed(
        &ix,
        &[ctx.accounts.from, ctx.accounts.to, ctx.accounts.base],
        ctx.signer_seeds,
    )
    .map_err(Into::into)
}

#[derive(Accounts)]
pub struct CreateAccountWithSeed<'info> {
    pub from: AccountInfo<'info>,
    pub to: AccountInfo<'info>,
    pub base: AccountInfo<'info>,
}

pub fn create_nonce_account<'a, 'b, 'c, 'info>(
    ctx: CpiContext<'a, 'b, 'c, 'info, CreateNonceAccount<'info>>,
    lamports: u64,
    authority: &Pubkey,
) -> Result<()> {
    let ixs = crate::solana_program::system_instruction::create_nonce_account(
        ctx.accounts.from.key,
        ctx.accounts.nonce.key,
        authority,
        lamports,
    );
    crate::solana_program::program::invoke_signed(
        &ixs[0],
        &[ctx.accounts.from, ctx.accounts.nonce.clone()],
        ctx.signer_seeds,
    )?;

    crate::solana_program::program::invoke_signed(
        &ixs[1],
        &[
            ctx.accounts.nonce,
            ctx.accounts.recent_blockhashes,
            ctx.accounts.rent,
        ],
        ctx.signer_seeds,
    )
    .map_err(Into::into)
}

#[derive(Accounts)]
pub struct CreateNonceAccount<'info> {
    pub from: AccountInfo<'info>,
    pub nonce: AccountInfo<'info>,
    pub recent_blockhashes: AccountInfo<'info>,
    pub rent: AccountInfo<'info>,
}

pub fn create_nonce_account_with_seed<'a, 'b, 'c, 'info>(
    ctx: CpiContext<'a, 'b, 'c, 'info, CreateNonceAccountWithSeed<'info>>,
    lamports: u64,
    seed: &str,
    authority: &Pubkey,
) -> Result<()> {
    let ixs = crate::solana_program::system_instruction::create_nonce_account_with_seed(
        ctx.accounts.from.key,
        ctx.accounts.nonce.key,
        ctx.accounts.base.key,
        seed,
        authority,
        lamports,
    );
    crate::solana_program::program::invoke_signed(
        &ixs[0],
        &[
            ctx.accounts.from,
            ctx.accounts.nonce.clone(),
            ctx.accounts.base,
        ],
        ctx.signer_seeds,
    )?;

    crate::solana_program::program::invoke_signed(
        &ixs[1],
        &[
            ctx.accounts.nonce,
            ctx.accounts.recent_blockhashes,
            ctx.accounts.rent,
        ],
        ctx.signer_seeds,
    )
    .map_err(Into::into)
}

#[derive(Accounts)]
pub struct CreateNonceAccountWithSeed<'info> {
    pub from: AccountInfo<'info>,
    pub nonce: AccountInfo<'info>,
    pub base: AccountInfo<'info>,
    pub recent_blockhashes: AccountInfo<'info>,
    pub rent: AccountInfo<'info>,
}

pub fn transfer<'a, 'b, 'c, 'info>(
    ctx: CpiContext<'a, 'b, 'c, 'info, Transfer<'info>>,
    lamports: u64,
) -> Result<()> {
    #[cfg(feature = "certora")]
    {
        model::transfer(&ctx.accounts.from, &ctx.accounts.to, lamports)
    }
    #[cfg(not(feature = "certora"))]
    {
        let ix = crate::solana_program::system_instruction::transfer(
            ctx.accounts.from.key,
            ctx.accounts.to.key,
            lamports,
        );
        crate::solana_program::program::invoke_signed(
            &ix,
            &[ctx.accounts.from, ctx.accounts.to],
            ctx.signer_seeds,
        )
        .map_err(Into::into)
    }
}

#[derive(Accounts)]
pub struct Transfer<'info> {
    pub from: AccountInfo<'info>,
    pub to: AccountInfo<'info>,
}

pub fn transfer_with_seed<'a, 'b, 'c, 'info>(
    ctx: CpiContext<'a, 'b, 'c, 'info, TransferWithSeed<'info>>,
    from_seed: String,
    from_owner: &Pubkey,
    lamports: u64,
) -> Result<()> {
    let ix = crate::solana_program::system_instruction::transfer_with_seed(
        ctx.accounts.from.key,
        ctx.accounts.base.key,
        from_seed,
        from_owner,
        ctx.accounts.to.key,
        lamports,
    );
    crate::solana_program::program::invoke_signed(
        &ix,
        &[ctx.accounts.from, ctx.accounts.base, ctx.accounts.to],
        ctx.signer_seeds,
    )
    .map_err(Into::into)
}

#[derive(Accounts)]
pub struct TransferWithSeed<'info> {
    pub from: AccountInfo<'info>,
    pub base: AccountInfo<'info>,
    pub to: AccountInfo<'info>,
}

pub fn withdraw_nonce_account<'a, 'b, 'c, 'info>(
    ctx: CpiContext<'a, 'b, 'c, 'info, WithdrawNonceAccount<'info>>,
    lamports: u64,
) -> Result<()> {
    let ix = crate::solana_program::system_instruction::withdraw_nonce_account(
        ctx.accounts.nonce.key,
        ctx.accounts.authorized.key,
        ctx.accounts.to.key,
        lamports,
    );
    crate::solana_program::program::invoke_signed(
        &ix,
        &[
            ctx.accounts.nonce,
            ctx.accounts.to,
            ctx.accounts.recent_blockhashes,
            ctx.accounts.rent,
            ctx.accounts.authorized,
        ],
        ctx.signer_seeds,
    )
    .map_err(Into::into)
}

#[derive(Accounts)]
pub struct WithdrawNonceAccount<'info> {
    pub nonce: AccountInfo<'info>,
    pub to: AccountInfo<'info>,
    pub recent_blockhashes: AccountInfo<'info>,
    pub rent: AccountInfo<'info>,
    pub authorized: AccountInfo<'info>,
}
