from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.sign_in_security_settings import SignInSecuritySettings
from typing import cast



def _get_kwargs(
    *,
    body: SignInSecuritySettings,

) -> dict[str, Any]:
    headers: dict[str, Any] = {}


    

    

    _kwargs: dict[str, Any] = {
        "method": "put",
        "url": "/api/v1/system/sign-in-security",
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | SignInSecuritySettings:
    if response.status_code == 200:
        response_200 = SignInSecuritySettings.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | SignInSecuritySettings]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient | Client,
    body: SignInSecuritySettings,

) -> Response[ErrorResponse | SignInSecuritySettings]:
    """ PUT /system/sign-in-security — every node takes the SIP limits within a
    few seconds, keeping its blocks; the web lockout applies to the next
    sign-in.

    Args:
        body (SignInSecuritySettings): The platform's sign-in security: one row.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SignInSecuritySettings]
     """


    kwargs = _get_kwargs(
        body=body,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    *,
    client: AuthenticatedClient | Client,
    body: SignInSecuritySettings,

) -> ErrorResponse | SignInSecuritySettings | None:
    """ PUT /system/sign-in-security — every node takes the SIP limits within a
    few seconds, keeping its blocks; the web lockout applies to the next
    sign-in.

    Args:
        body (SignInSecuritySettings): The platform's sign-in security: one row.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SignInSecuritySettings
     """


    return sync_detailed(
        client=client,
body=body,

    ).parsed

async def asyncio_detailed(
    *,
    client: AuthenticatedClient | Client,
    body: SignInSecuritySettings,

) -> Response[ErrorResponse | SignInSecuritySettings]:
    """ PUT /system/sign-in-security — every node takes the SIP limits within a
    few seconds, keeping its blocks; the web lockout applies to the next
    sign-in.

    Args:
        body (SignInSecuritySettings): The platform's sign-in security: one row.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SignInSecuritySettings]
     """


    kwargs = _get_kwargs(
        body=body,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    *,
    client: AuthenticatedClient | Client,
    body: SignInSecuritySettings,

) -> ErrorResponse | SignInSecuritySettings | None:
    """ PUT /system/sign-in-security — every node takes the SIP limits within a
    few seconds, keeping its blocks; the web lockout applies to the next
    sign-in.

    Args:
        body (SignInSecuritySettings): The platform's sign-in security: one row.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SignInSecuritySettings
     """


    return (await asyncio_detailed(
        client=client,
body=body,

    )).parsed
