from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast

if TYPE_CHECKING:
  from ..models.code_rule_body import CodeRuleBody





T = TypeVar("T", bound="AccountCodePolicyRequest")



@_attrs_define
class AccountCodePolicyRequest:
    """ The policy, written whole.

        Attributes:
            cmc (CodeRuleBody): When one kind of code is asked for.
            fac (CodeRuleBody): When one kind of code is asked for.
     """

    cmc: CodeRuleBody
    fac: CodeRuleBody





    def to_dict(self) -> dict[str, Any]:
        from ..models.code_rule_body import CodeRuleBody # noqa: PLC0415
        cmc = self.cmc.to_dict()

        fac = self.fac.to_dict()


        field_dict: dict[str, Any] = {}

        field_dict.update({
            "cmc": cmc,
            "fac": fac,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.code_rule_body import CodeRuleBody # noqa: PLC0415
        d = dict(src_dict)
        cmc = CodeRuleBody.from_dict(d.pop("cmc"))




        fac = CodeRuleBody.from_dict(d.pop("fac"))




        account_code_policy_request = cls(
            cmc=cmc,
            fac=fac,
        )

        return account_code_policy_request

